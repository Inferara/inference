//! Lowering from the owned CST to an [`AstArena`] (issue #62, Phase 5).
//!
//! This is a near-mechanical 1:1 port of `inference_ast::builder::Builder`, the
//! legacy tree-sitter CST→AST lowering. The parity law (design §0) requires the
//! produced `AstArena` to be **byte-identical** to the one `Builder` produces, so
//! every method here mirrors a `build_*` method in `builder.rs`: same
//! decomposition, same arena `alloc` call **order** (arena IDs are sequential
//! `la_arena` indices, so order *is* identity) and the same [`Location`].
//!
//! Where `builder.rs` navigates the tree-sitter CST by field name or named-child
//! index, this navigates our owned CST ([`SyntaxNode`]) by node kind and
//! position (design §7). The CST mirrors the grammar rule names, hidden `_rules`
//! are inlined, and node [`Location`]s already carry tree-sitter's byte span and
//! 1-based line/byte-column (Phase 1/3), so locations come straight from the
//! node's own `loc`.
//!
//! For valid inputs there are no error/placeholder nodes; the `lower_error_*`
//! paths exist only to keep the dispatch total and the lowering panic-free, which
//! the never-panic guarantee depends on (the oracle compares only valid sources).

use inference_ast::arena::AstArena;
use inference_ast::ids::{BlockId, DefId, ExprId, IdentId, StmtId, TypeId};
use inference_ast::nodes::{
    ArgData, ArgKind, ArithMode, BlockData, BlockKind, Def, DefData, Directive, Expr, ExprData,
    Field, Ident, Location, ModuleRef, OperatorKind, SimpleTypeKind, SourceFileData, Stmt, StmtData,
    TypeData, TypeNode, UnaryOperatorKind, UseDirective, Visibility,
};

use crate::errors::ParseError;
use crate::syntax_kind::SyntaxKind;
use crate::syntax_tree::SyntaxNode;

/// Lowers an owned CST into an [`AstArena`], mirroring `builder.rs` allocation
/// order so the arena is byte-identical to the legacy tree-sitter path.
pub(crate) struct Lowering<'s> {
    arena: AstArena,
    errors: Vec<ParseError>,
    src: &'s str,
    module_path: Vec<String>,
}

impl<'s> Lowering<'s> {
    /// Creates a lowering over `src`, the original source string (needed to slice
    /// identifier/literal text and to store as `SourceFileData.source`).
    ///
    /// The lowered file is stamped as the **entry** (empty module path), matching
    /// the single-file `parse` contract.
    pub(crate) fn new(src: &'s str) -> Self {
        Self::into_arena(AstArena::default(), src, Vec::new())
    }

    /// Creates a lowering that appends a file with `module_path` into an existing
    /// `arena`, for multi-file project parsing. Passing an empty `module_path`
    /// stamps the file as the entry; non-empty segments name its namespace.
    pub(crate) fn into_arena(arena: AstArena, src: &'s str, module_path: Vec<String>) -> Self {
        Self {
            arena,
            errors: Vec::new(),
            src,
            module_path,
        }
    }

    /// Lowers `root` (a `SourceFile` node) and returns the arena plus any errors
    /// the lowering itself collected (malformed dispatch only — valid sources
    /// produce none).
    pub(crate) fn lower(mut self, root: &SyntaxNode) -> (AstArena, Vec<ParseError>) {
        self.lower_source_file(root);
        (self.arena, self.errors)
    }

    /// Mirrors `Builder::build_ast`: iterate the root's children, routing
    /// `use_directive`s to directives and everything else to `lower_definition`,
    /// then alloc the `SourceFileData` **last** (after all defs/directives).
    fn lower_source_file(&mut self, root: &SyntaxNode) {
        let location = self.whole_source_location();
        let source = self.src.to_string();

        let mut defs = Vec::new();
        let mut directives = Vec::new();

        for child in root.node_children() {
            match child.kind {
                SyntaxKind::UseDirective => {
                    directives.push(Directive::Use(self.lower_use_directive(child)));
                }
                SyntaxKind::TypeDefinitionStatement => {
                    // A type alias has no AST form: the grammar keeps the node
                    // only so it can report on it, and the parse already failed.
                    // Dropping it here is what lets the AST carry no alias.
                }
                _ => {
                    let def_id = self.lower_definition(child);
                    defs.push(def_id);
                }
            }
        }

        let module_path = std::mem::take(&mut self.module_path);
        self.arena.source_files.alloc(SourceFileData {
            location,
            source,
            defs,
            directives,
            module_path,
        });
    }

    /// Mirrors `Builder::build_use_directive`. The two grammar forms are
    /// distinguished by a `from` string literal:
    /// - braced form `use { types } from "lit";`: `from` holds the literal text,
    ///   `segments` is empty, `imported_types` are the braced identifiers;
    /// - path form `use a::b::{ types };`: `from` is `None`, `segments` are the
    ///   `::`-separated identifiers before the brace list, `imported_types` are
    ///   the braced identifiers (or empty when there is no brace list).
    ///
    /// The two identifier roles are tree-sitter's `segment` vs `imported_type`
    /// fields; our CST tags neither, so we split on the `{` that opens the
    /// imported-type list: identifiers before it are segments, those after it are
    /// imported types. Alloc order matches `builder.rs`: for the `from` form only
    /// imported types are allocated; for the path form the segments are allocated
    /// first, then the imported types.
    fn lower_use_directive(&mut self, node: &SyntaxNode) -> UseDirective {
        use crate::syntax_tree::SyntaxElement;
        let location = node.loc;
        // A `pub use` lowers a leading `Visibility` node child. It is not an
        // `Identifier`, so the positional bucketing below ignores it and the
        // segment/imported-type split is unaffected.
        let vis = self.visibility(node);

        // Three identifier buckets, keyed by position relative to the `{ … }`
        // import list and the `from` keyword:
        //   * inside braces            → imported types
        //   * before any brace, no `from` → path-form module segments
        //   * after `from`, outside braces → `from`-clause module reference
        let mut path_segments: Vec<&SyntaxNode> = Vec::new();
        let mut imported: Vec<&SyntaxNode> = Vec::new();
        let mut from_segments: Vec<&SyntaxNode> = Vec::new();
        let mut in_braces = false;
        let mut after_from = false;
        let mut braced = false;
        for element in &node.children {
            match element {
                SyntaxElement::Token(t) if t.kind == SyntaxKind::LBrace => {
                    in_braces = true;
                    braced = true;
                }
                SyntaxElement::Token(t) if t.kind == SyntaxKind::RBrace => in_braces = false,
                SyntaxElement::Token(t) if t.kind == SyntaxKind::FromKw => after_from = true,
                SyntaxElement::Node(n) if n.kind == SyntaxKind::Identifier => {
                    if in_braces {
                        imported.push(n);
                    } else if after_from {
                        from_segments.push(n);
                    } else {
                        path_segments.push(n);
                    }
                }
                _ => {}
            }
        }

        let from = if from_segments.is_empty() {
            None
        } else {
            Some(ModuleRef {
                segments: from_segments
                    .into_iter()
                    .map(|segment| self.lower_identifier(segment))
                    .collect(),
            })
        };
        let segments: Vec<IdentId> = path_segments
            .into_iter()
            .map(|segment| self.lower_identifier(segment))
            .collect();
        let imported_types: Vec<IdentId> = imported
            .into_iter()
            .map(|imported_type| self.lower_identifier(imported_type))
            .collect();

        UseDirective {
            location,
            vis,
            imported_types,
            segments,
            braced,
            from,
        }
    }

    /// Mirrors `Builder::build_definition`: dispatch on node kind.
    fn lower_definition(&mut self, node: &SyntaxNode) -> DefId {
        match node.kind {
            SyntaxKind::SpecDefinition => self.lower_spec_definition(node),
            SyntaxKind::StructDefinition => self.lower_struct_definition(node),
            SyntaxKind::EnumDefinition => self.lower_enum_definition(node),
            SyntaxKind::ConstantDefinition => self.lower_constant_definition(node),
            SyntaxKind::FunctionDefinition => self.lower_function_definition(node),
            SyntaxKind::ExternalFunctionDefinition => self.lower_external_function_definition(node),
            _ => {
                self.push_error(
                    node,
                    format!("Unexpected definition kind '{:?}'", node.kind),
                );
                self.create_error_definition(node)
            }
        }
    }

    /// Mirrors `Builder::create_error_definition`: an `<error>` identifier and an
    /// empty regular block under a placeholder private function.
    fn create_error_definition(&mut self, node: &SyntaxNode) -> DefId {
        let location = node.loc;
        let name = self.arena.idents.alloc(Ident {
            location,
            name: "<error>".to_string(),
        });
        let body = self.arena.blocks.alloc(BlockData {
            location,
            block_kind: BlockKind::Regular,
            stmts: vec![],
        });
        self.arena.defs.alloc(DefData {
            location,
            kind: Def::Function {
                name,
                vis: Visibility::Private,
                type_params: vec![],
                args: vec![],
                returns: None,
                body,
            },
        })
    }

    /// Mirrors `Builder::build_spec_definition`: the name identifier first, then
    /// each nested definition, then the `DefData`. Spec visibility is hardcoded
    /// to the default (`Private`), matching `builder.rs`.
    fn lower_spec_definition(&mut self, node: &SyntaxNode) -> DefId {
        let location = node.loc;
        let name = self.lower_name_or_error(self.first_identifier(node), node);
        let mut defs = Vec::new();

        // Lower only the nested definitions. A spec node's non-definition node
        // children are the name `Identifier` and, on the `pub spec` error path, a
        // stray `Visibility` node; both are filtered out so an already-rejected
        // `pub spec` does not cascade a second diagnostic from re-lowering the
        // name as if it were a definition. A rejected type alias is filtered for
        // the same reason: it has no AST form to lower to.
        for child in node.node_children().filter(|child| {
            !matches!(
                child.kind,
                SyntaxKind::Identifier
                    | SyntaxKind::Visibility
                    | SyntaxKind::TypeDefinitionStatement
            )
        }) {
            let def_id = self.lower_definition(child);
            defs.push(def_id);
        }

        self.arena.defs.alloc(DefData {
            location,
            kind: Def::Spec {
                name,
                vis: Visibility::default(),
                defs,
            },
        })
    }

    /// Mirrors `Builder::build_enum_definition`: name identifier first, then the
    /// variant identifiers, then the `DefData`. The name is the first
    /// `Identifier` child; the remaining `Identifier` children are variants.
    fn lower_enum_definition(&mut self, node: &SyntaxNode) -> DefId {
        let location = node.loc;
        let mut idents = node.children_of(SyntaxKind::Identifier);
        // The name is the first `Identifier` child (parsed via `types::identifier`,
        // which always completes a node), and the rest are variants. A nameless
        // `enum {` still emits a zero-width name node, but fall back to `<error>`
        // for totality should one ever be absent (design §8).
        let name_node = idents.next();
        let variant_nodes: Vec<&SyntaxNode> = idents.collect();
        let name = self.lower_name_or_error(name_node, node);
        let variants: Vec<IdentId> = variant_nodes
            .into_iter()
            .map(|variant| self.lower_identifier(variant))
            .collect();

        self.arena.defs.alloc(DefData {
            location,
            kind: Def::Enum {
                name,
                vis: self.visibility(node),
                variants,
            },
        })
    }

    /// Mirrors `Builder::build_struct_definition`: name identifier, then each
    /// field (`type` then `name`, see `lower_struct_field`), then each method
    /// (a `function_definition`), then the `DefData`.
    fn lower_struct_definition(&mut self, node: &SyntaxNode) -> DefId {
        let location = node.loc;
        let name = self.lower_name_or_error(self.first_identifier(node), node);

        let field_nodes: Vec<&SyntaxNode> = node.children_of(SyntaxKind::StructField).collect();
        let fields: Vec<Field> = field_nodes
            .into_iter()
            .map(|field| self.lower_struct_field(field))
            .collect();

        let method_nodes: Vec<&SyntaxNode> =
            node.children_of(SyntaxKind::FunctionDefinition).collect();
        let methods: Vec<DefId> = method_nodes
            .into_iter()
            .map(|method| self.lower_function_definition(method))
            .collect();

        self.arena.defs.alloc(DefData {
            location,
            kind: Def::Struct {
                name,
                vis: self.visibility(node),
                fields,
                methods,
            },
        })
    }

    /// Mirrors `Builder::build_struct_field`: **type then name**. The field's CST
    /// is `Identifier : Type`, so the name is the `Identifier` and the type is the
    /// remaining (type) node.
    fn lower_struct_field(&mut self, node: &SyntaxNode) -> Field {
        let name_ident = self.first_identifier(node);
        // The type follows `:`; a malformed field (`a: ;` / `a:`) has no type
        // node because the grammar's `type_(p)` error path completes nothing, so
        // fall back to a `Unit` placeholder (design §8).
        let ty = self.lower_type_after_colon_or_unit(node, node.loc);
        let name = self.lower_name_or_error(name_ident, node);
        Field { name, ty }
    }

    /// Mirrors `Builder::build_constant_definition`: **type, then name, then
    /// value**. The CST holds an `Identifier` (name), a type node, and a value
    /// expression. On a malformed (error-recovery) const that is missing its type
    /// or value, a unit placeholder is synthesized so lowering stays total.
    fn lower_constant_definition(&mut self, node: &SyntaxNode) -> DefId {
        let location = node.loc;
        let ty = self.lower_type_after_colon_or_unit(node, location);
        let name = self.lower_name_or_error(self.first_identifier(node), node);
        let value = self.lower_value_after_eq_or_unit(node, location);

        self.arena.defs.alloc(DefData {
            location,
            kind: Def::Constant {
                name,
                vis: self.visibility(node),
                ty,
                value,
            },
        })
    }

    /// Mirrors `Builder::build_function_definition` exactly. Alloc order: each
    /// argument (each `argument_declaration`: **type then name**), then the
    /// type-parameter identifiers, then the `returns` type, then the function
    /// `name` identifier, then the body block, and finally the `DefData`.
    fn lower_function_definition(&mut self, node: &SyntaxNode) -> DefId {
        let location = node.loc;
        let mut args = Vec::new();
        let mut returns = None;
        let mut type_params = Vec::new();

        if let Some(argument_list_node) = node.child(SyntaxKind::ArgumentList) {
            let arg_nodes: Vec<&SyntaxNode> = argument_list_node.node_children().collect();
            args = arg_nodes
                .into_iter()
                .map(|arg| self.lower_argument_data(arg))
                .collect();
        }

        if let Some(type_params_node) = node.child(SyntaxKind::TypeArgumentListDefinition) {
            let tp_nodes: Vec<&SyntaxNode> = type_params_node
                .children_of(SyntaxKind::Identifier)
                .collect();
            type_params = tp_nodes
                .into_iter()
                .map(|tp| self.lower_identifier(tp))
                .collect();
        }

        if let Some(returns_node) = self.function_return_type(node) {
            returns = Some(self.lower_type(returns_node));
        }

        let name = self.lower_name_or_error(self.first_identifier(node), node);
        let body = if let Some(body_node) = self.function_body(node) {
            self.lower_block(body_node)
        } else {
            self.push_error(node, "Missing function body".to_string());
            self.arena.blocks.alloc(BlockData {
                location,
                block_kind: BlockKind::Regular,
                stmts: vec![],
            })
        };

        self.arena.defs.alloc(DefData {
            location,
            kind: Def::Function {
                name,
                vis: self.visibility(node),
                type_params,
                args,
                returns,
                body,
            },
        })
    }

    /// Mirrors `Builder::build_external_function_definition`: name identifier
    /// first, then each argument, then the `returns` type, then the `DefData`.
    /// External-function visibility is hardcoded to the default (`Private`).
    fn lower_external_function_definition(&mut self, node: &SyntaxNode) -> DefId {
        let location = node.loc;
        let name = self.lower_name_or_error(self.first_identifier(node), node);
        let mut returns = None;

        let args: Vec<ArgData> =
            if let Some(argument_list_node) = node.child(SyntaxKind::ArgumentList) {
                let arg_nodes: Vec<&SyntaxNode> = argument_list_node.node_children().collect();
                arg_nodes
                    .into_iter()
                    .map(|arg| self.lower_argument_data(arg))
                    .collect()
            } else {
                Vec::new()
            };

        if let Some(returns_node) = self.function_return_type(node) {
            returns = Some(self.lower_type(returns_node));
        }

        self.arena.defs.alloc(DefData {
            location,
            kind: Def::ExternFunction {
                name,
                vis: Visibility::default(),
                args,
                returns,
            },
        })
    }

    /// Mirrors `Builder::build_argument_data`, dispatching on the argument node
    /// kind. For `argument_declaration` the alloc order is **type then name**.
    fn lower_argument_data(&mut self, node: &SyntaxNode) -> ArgData {
        let location = node.loc;
        match node.kind {
            SyntaxKind::ArgumentDeclaration => {
                let name_node = self.first_identifier(node);
                // The type follows `:`; a malformed argument (`a: )`) has no type
                // node, so fall back to a `Unit` placeholder (design §8).
                let ty = self.lower_type_after_colon_or_unit(node, location);
                let is_mut = node.child(SyntaxKind::MutKeyword).is_some();
                let name = self.lower_name_or_error(name_node, node);
                ArgData {
                    location,
                    kind: ArgKind::Named { name, ty, is_mut },
                }
            }
            SyntaxKind::SelfReference => {
                let is_mut = node.child(SyntaxKind::MutKeyword).is_some();
                ArgData {
                    location,
                    kind: ArgKind::SelfRef { is_mut },
                }
            }
            SyntaxKind::IgnoreArgument => {
                // The type follows `:`; a malformed ignore argument (`_: )`) has
                // no type node, so fall back to a `Unit` placeholder (design §8).
                let ty = self.lower_type_after_colon_or_unit(node, location);
                ArgData {
                    location,
                    kind: ArgKind::Ignored { ty },
                }
            }
            _ => {
                let ty = self.lower_type(node);
                ArgData {
                    location,
                    kind: ArgKind::TypeOnly(ty),
                }
            }
        }
    }

    /// Mirrors `Builder::build_block`, dispatching on block kind. Non-det blocks
    /// (`assume`/`forall`/`exists`/`unique`) wrap a `block`; the inner block's
    /// statements become the wrapper's statements with the matching `BlockKind`.
    fn lower_block(&mut self, node: &SyntaxNode) -> BlockId {
        let location = node.loc;
        match node.kind {
            SyntaxKind::AssumeBlock => self.lower_nondet_block(node, location, BlockKind::Assume),
            SyntaxKind::ForallBlock => self.lower_nondet_block(node, location, BlockKind::Forall),
            SyntaxKind::ExistsBlock => self.lower_nondet_block(node, location, BlockKind::Exists),
            SyntaxKind::UniqueBlock => self.lower_nondet_block(node, location, BlockKind::Unique),
            SyntaxKind::Block => {
                let stmts = self.lower_block_statements(node);
                self.arena.blocks.alloc(BlockData {
                    location,
                    block_kind: BlockKind::Regular,
                    stmts,
                })
            }
            _ => {
                self.push_error(node, format!("Unexpected block type '{:?}'", node.kind));
                self.create_error_block(node)
            }
        }
    }

    /// Lowers a non-det block: its body is the inner `Block` child (matching
    /// tree-sitter's `body` field), defaulting to no statements if absent.
    fn lower_nondet_block(
        &mut self,
        node: &SyntaxNode,
        location: Location,
        block_kind: BlockKind,
    ) -> BlockId {
        let stmts = node
            .child(SyntaxKind::Block)
            .map(|body_node| self.lower_block_statements(body_node))
            .unwrap_or_default();
        self.arena.blocks.alloc(BlockData {
            location,
            block_kind,
            stmts,
        })
    }

    /// Mirrors `Builder::create_error_block`: an empty regular block.
    fn create_error_block(&mut self, node: &SyntaxNode) -> BlockId {
        let location = node.loc;
        self.arena.blocks.alloc(BlockData {
            location,
            block_kind: BlockKind::Regular,
            stmts: vec![],
        })
    }

    /// Mirrors `Builder::build_block_statements`: lower each named child of the
    /// block in source order. (Our CST node-children are exactly tree-sitter's
    /// named children.) A rejected type alias is dropped rather than lowered: it
    /// has no AST form, and the parse that produced the node already failed.
    fn lower_block_statements(&mut self, node: &SyntaxNode) -> Vec<StmtId> {
        let stmt_nodes: Vec<&SyntaxNode> = node
            .node_children()
            .filter(|child| child.kind != SyntaxKind::TypeDefinitionStatement)
            .collect();
        stmt_nodes
            .into_iter()
            .map(|child| self.lower_statement(child))
            .collect()
    }

    /// Mirrors `Builder::build_statement`, dispatching on node kind. Replicates
    /// `builder.rs` alloc order per arm — notably `return;` with no expression
    /// still allocates a `UnitLiteral` expression, and `variable_definition` is
    /// **type, then name, then value**.
    #[allow(clippy::too_many_lines)]
    fn lower_statement(&mut self, node: &SyntaxNode) -> StmtId {
        let location = node.loc;
        match node.kind {
            SyntaxKind::AssignStatement => {
                let mut exprs = node.node_children();
                // guaranteed: `expression_or_assign_statement` is reached only at
                // an expression-start token, so the left-hand expression node is
                // always present.
                let left_node = exprs.next().expect("assign has a left expression");
                let left = self.lower_expression(left_node);
                // The right-hand side follows `=`; an EOF-truncated `x =` leaves
                // no node, so fall back to an `<error>` expression (design §8).
                let right = self.lower_expression_or_error(exprs.next(), node);
                self.arena.stmts.alloc(StmtData {
                    location,
                    kind: Stmt::Assign { left, right },
                })
            }
            SyntaxKind::Block
            | SyntaxKind::ForallBlock
            | SyntaxKind::AssumeBlock
            | SyntaxKind::ExistsBlock
            | SyntaxKind::UniqueBlock => {
                let block_id = self.lower_block(node);
                self.arena.stmts.alloc(StmtData {
                    location,
                    kind: Stmt::Block(block_id),
                })
            }
            SyntaxKind::ExpressionStatement => {
                if let Some(expr_node) = node.nth_node(0) {
                    let expr_id = self.lower_expression(expr_node);
                    self.arena.stmts.alloc(StmtData {
                        location,
                        kind: Stmt::Expr(expr_id),
                    })
                } else {
                    self.create_error_statement(node)
                }
            }
            SyntaxKind::ReturnStatement => {
                let expr_id = if let Some(expr_node) = node.nth_node(0) {
                    self.lower_expression(expr_node)
                } else {
                    self.arena.exprs.alloc(ExprData {
                        location,
                        kind: Expr::UnitLiteral,
                    })
                };
                self.arena.stmts.alloc(StmtData {
                    location,
                    kind: Stmt::Return { expr: expr_id },
                })
            }
            SyntaxKind::LoopStatement => {
                let condition = self.loop_condition(node).map(|n| self.lower_expression(n));
                let body = if let Some(body_block) = self.loop_body(node) {
                    self.lower_block(body_block)
                } else {
                    self.push_error(node, "Missing loop body".to_string());
                    self.arena.blocks.alloc(BlockData {
                        location,
                        block_kind: BlockKind::Regular,
                        stmts: vec![],
                    })
                };
                self.arena.stmts.alloc(StmtData {
                    location,
                    kind: Stmt::Loop { condition, body },
                })
            }
            SyntaxKind::IfStatement => self.lower_if_statement(node, location),
            SyntaxKind::VariableDefinitionStatement => {
                let ty = self.lower_type_after_colon_or_unit(node, location);
                let name = self.lower_name_or_error(self.first_identifier(node), node);
                let is_mut = node.child(SyntaxKind::MutKeyword).is_some();
                let value = self
                    .value_expression_child(node)
                    .map(|n| self.lower_expression(n));

                self.arena.stmts.alloc(StmtData {
                    location,
                    kind: Stmt::VarDef {
                        name,
                        ty,
                        value,
                        is_mut,
                    },
                })
            }
            SyntaxKind::AssertStatement => {
                // `assert_statement` parses its expression unconditionally, so an
                // EOF-truncated `assert` leaves no expression node; fall back to
                // an `<error>` expression (design §8).
                let expr_id = self.lower_expression_or_error(node.nth_node(0), node);
                self.arena.stmts.alloc(StmtData {
                    location,
                    kind: Stmt::Assert { expr: expr_id },
                })
            }
            SyntaxKind::BreakStatement => self.arena.stmts.alloc(StmtData {
                location,
                kind: Stmt::Break,
            }),
            SyntaxKind::ConstantDefinition => {
                let def_id = self.lower_constant_definition(node);
                self.arena.stmts.alloc(StmtData {
                    location,
                    kind: Stmt::ConstDef(def_id),
                })
            }
            _ => {
                self.push_error(node, format!("Unexpected statement type '{:?}'", node.kind));
                self.create_error_statement(node)
            }
        }
    }

    /// Lowers an `if` / `else if` / `else` chain. The grammar flattens the whole
    /// chain into a single `IfStatement` CST node whose node-children interleave,
    /// in source order, as `cond0, block0, cond1, block1, …` followed by an
    /// optional final block for a bare `else`. The AST has no dedicated else-if
    /// form, so the chain is desugared into nested [`Stmt::If`]s: each `else if`
    /// becomes the enclosing arm's `else_block`, a synthetic regular block that
    /// wraps the nested `Stmt::If`. That is exactly the shape an explicit
    /// `else { if … }` produces, so type checking, analysis and codegen need no
    /// special handling for else-if.
    ///
    /// With `k` conditions, arm `i` pairs `conditions[i]` with `blocks[i]`; a
    /// bare `else` is present iff there is at least one arm and one block beyond
    /// the `k` arm blocks. The nesting is built right-to-left: the `else` chain
    /// starts at the bare-`else` block (only seeded when `k > 0`, so a lone
    /// block on a conditionless `if` stays the synthetic arm's body rather than
    /// being lowered twice), then arms `k-1 … 0` are folded in, wrapping
    /// every arm but the outermost in a synthetic block so it can serve as the
    /// previous arm's `else_block`. The outermost `Stmt::If` spans the whole
    /// if-statement, so a hit anywhere in the statement (its condition or any
    /// arm) descends into it. Every nested `else if` arm (and its synthetic
    /// wrapper) spans from its own condition to the end of the statement, since
    /// that arm's subtree always reaches the final `else`. At least one arm is
    /// always emitted so malformed input (missing condition or body) still
    /// lowers to an `if`, keeping lowering total.
    fn lower_if_statement(&mut self, node: &SyntaxNode, location: Location) -> StmtId {
        let conditions = self.if_conditions(node);
        let blocks = self.if_arm_blocks(node);
        let arm_count = conditions.len();

        let mut else_chain = if arm_count > 0 && blocks.len() > arm_count {
            Some(self.lower_block(blocks[arm_count]))
        } else {
            None
        };

        let mut outermost = None;
        for i in (0..arm_count.max(1)).rev() {
            let arm_location = if i == 0 {
                location
            } else {
                let start_loc = conditions
                    .get(i)
                    .map(|cond| cond.loc)
                    .or_else(|| blocks.get(i).map(|block| block.loc))
                    .unwrap_or(location);
                Location::new(
                    start_loc.offset_start,
                    location.offset_end,
                    start_loc.start_line,
                    start_loc.start_column,
                    location.end_line,
                    location.end_column,
                )
            };
            let condition = if let Some(cond) = conditions.get(i) {
                self.lower_expression(cond)
            } else {
                self.push_error(node, "Missing if condition".to_string());
                self.create_error_expr(node)
            };
            let then_block = if let Some(block) = blocks.get(i) {
                self.lower_block(block)
            } else {
                self.push_error(node, "Missing if body".to_string());
                self.arena.blocks.alloc(BlockData {
                    location: arm_location,
                    block_kind: BlockKind::Regular,
                    stmts: vec![],
                })
            };
            let stmt = self.arena.stmts.alloc(StmtData {
                location: arm_location,
                kind: Stmt::If {
                    condition,
                    then_block,
                    else_block: else_chain,
                },
            });
            if i > 0 {
                else_chain = Some(self.arena.blocks.alloc(BlockData {
                    location: arm_location,
                    block_kind: BlockKind::Regular,
                    stmts: vec![stmt],
                }));
            } else {
                outermost = Some(stmt);
            }
        }
        outermost.expect("if lowering always emits an outermost arm")
    }

    /// Mirrors `Builder::create_error_statement`: an `<error>` identifier
    /// expression wrapped in an `Expr` statement.
    fn create_error_statement(&mut self, node: &SyntaxNode) -> StmtId {
        let location = node.loc;
        let error_expr = self.create_error_expr(node);
        self.arena.stmts.alloc(StmtData {
            location,
            kind: Stmt::Expr(error_expr),
        })
    }

    /// Mirrors `Builder::create_error_expr`: an `<error>` identifier and an
    /// identifier expression referencing it.
    fn create_error_expr(&mut self, node: &SyntaxNode) -> ExprId {
        let location = node.loc;
        let error_ident = self.error_ident(location);
        self.arena.exprs.alloc(ExprData {
            location,
            kind: Expr::Identifier(error_ident),
        })
    }

    /// Lowers an optional operand expression, falling back to an `<error>`
    /// expression (located at `parent`) when the operand node is absent.
    ///
    /// The grammar's expression rules can leave an operand slot empty on an
    /// EOF-truncated input (`a +`, `-`, `(`, `a[`, `x =`, `assert` with nothing
    /// following), because `err_recover` at end of input records an error without
    /// emitting an `Error` node to fill the slot. This keeps lowering total
    /// (design §8); a well-formed expression always supplies the operand, so the
    /// fallback never perturbs valid-input arenas.
    fn lower_expression_or_error(
        &mut self,
        operand: Option<&SyntaxNode>,
        parent: &SyntaxNode,
    ) -> ExprId {
        match operand {
            Some(operand) => self.lower_expression(operand),
            None => {
                self.push_error(parent, "Expression is missing an operand".to_string());
                self.create_error_expr(parent)
            }
        }
    }

    /// Allocates an `<error>` placeholder [`Ident`] at `location`, mirroring the
    /// `<error>`-identifier idiom used by `create_error_definition`,
    /// `create_error_statement` and `create_error_expr`.
    ///
    /// Used where the grammar's error-recovery path can leave a required name
    /// child absent (a member name after `.`/`::`, a qualified name after `::`),
    /// so lowering stays total and never panics (design §8). It never fires on
    /// valid input — those CSTs always carry the name — so arena parity holds.
    fn error_ident(&mut self, location: Location) -> IdentId {
        self.arena.idents.alloc(Ident {
            location,
            name: "<error>".to_string(),
        })
    }

    /// Mirrors `Builder::build_expression`, dispatching on node kind. Replicates
    /// `builder.rs` alloc order per arm — `binary` is **left then right**, the
    /// postfix accesses are **expr then name**, etc.
    fn lower_expression(&mut self, node: &SyntaxNode) -> ExprId {
        let location = node.loc;
        match node.kind {
            SyntaxKind::ArrayIndexAccessExpression => {
                let mut children = node.node_children();
                // guaranteed: the postfix `array_index` rule completes this node
                // only after its base operand `lhs`, so the array node is present.
                let array_node = children.next().expect("index access has an array expr");
                let array = self.lower_expression(array_node);
                // The index follows `[`; an EOF-truncated `a[` leaves no node, so
                // fall back to an `<error>` expression (design §8).
                let index = self.lower_expression_or_error(children.next(), node);
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::ArrayIndexAccess { array, index },
                })
            }
            SyntaxKind::GenericName => {
                let type_id = self.lower_type(node);
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::Type(type_id),
                })
            }
            SyntaxKind::TypeQualifiedName => self.lower_qualified_name_expression(node),
            SyntaxKind::MemberAccessExpression => {
                // guaranteed: the postfix `member_access` rule completes this
                // node only after its base operand `lhs`, so the base node is
                // always present.
                let expr_node = node.nth_node(0).expect("member access has an expression");
                let expr = self.lower_expression(expr_node);
                let name = self.member_name_or_error(node);
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::MemberAccess { expr, name },
                })
            }
            SyntaxKind::TypeMemberAccessExpression => {
                // guaranteed: the postfix `type_member_access` rule completes
                // this node only after its base operand `lhs`.
                let expr_node = node
                    .nth_node(0)
                    .expect("type-member access has an expression");
                let expr = self.lower_expression(expr_node);
                let name = self.member_name_or_error(node);
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::TypeMemberAccess { expr, name },
                })
            }
            SyntaxKind::FunctionCallExpression => self.lower_function_call_expression(node),
            SyntaxKind::StructExpression => self.lower_struct_expression(node),
            SyntaxKind::PrefixUnaryExpression => {
                // guaranteed: `unary_expr` completes the prefix node only after
                // emitting the operator node (`op_marker.complete`), so the
                // operator child is always present.
                let operator_node = node
                    .node_children()
                    .find(|n| is_unary_operator_node(n.kind))
                    .expect("prefix unary has an operator node");
                let op = match operator_node.kind {
                    SyntaxKind::UnaryNot => UnaryOperatorKind::Not,
                    SyntaxKind::UnaryMinus => UnaryOperatorKind::Neg,
                    SyntaxKind::UnaryBitnot => UnaryOperatorKind::BitNot,
                    // guaranteed: the `find` above admits only these three kinds.
                    other => unreachable!("Unexpected unary operator node: {other:?}"),
                };
                // The operand follows the operator; an EOF-truncated `-` leaves no
                // operand node, so fall back to an `<error>` expression (§8).
                let inner_node = node
                    .node_children()
                    .find(|n| !is_unary_operator_node(n.kind));
                let inner = self.lower_expression_or_error(inner_node, node);
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::PrefixUnary { expr: inner, op },
                })
            }
            SyntaxKind::ParenthesizedExpression => {
                // The inner expression follows `(`; an EOF-truncated `(` leaves no
                // node, so fall back to an `<error>` expression (design §8).
                let inner = self.lower_expression_or_error(node.nth_node(0), node);
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::Parenthesized { expr: inner },
                })
            }
            SyntaxKind::BinaryExpression => self.lower_binary_expression(node),
            SyntaxKind::CastExpression => {
                // The operand precedes `as`. The target is found by position, not
                // by kind: a name is both a type and an expression node kind. A
                // target the grammar could not parse has already been reported,
                // so it falls back to the unit type without a second diagnostic.
                let expr = self.lower_expression_or_error(node.nth_node(0), node);
                let ty = match self.node_after_token(node, SyntaxKind::AsKw) {
                    Some(type_node) => self.lower_type(type_node),
                    None => self.alloc_simple_type(location, SimpleTypeKind::Unit),
                };
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::Cast { expr, ty },
                })
            }
            SyntaxKind::BoolLiteral
            | SyntaxKind::StringLiteral
            | SyntaxKind::NumberLiteral
            | SyntaxKind::ArrayLiteral
            | SyntaxKind::ArrayRepeat
            | SyntaxKind::UnitLiteral => self.lower_literal(node),
            SyntaxKind::UzumakiKeyword => self.arena.exprs.alloc(ExprData {
                location,
                kind: Expr::Uzumaki,
            }),
            SyntaxKind::ArithModeExpression => {
                // guaranteed: `arith_mode` bumps the keyword that selected the
                // rule before opening the node, so exactly one of the two is
                // present.
                let mode = node
                    .first_token_of_any(&[SyntaxKind::CheckedKw, SyntaxKind::WrappingKw])
                    .map_or(ArithMode::DEFAULT, |token| match token.kind {
                        SyntaxKind::CheckedKw => ArithMode::Checked,
                        _ => ArithMode::Wrapping,
                    });
                // The annotated expression follows `(`. Where the grammar found
                // neither — the keyword written bare, or with empty parentheses
                // — it has already said so in a sentence naming the fix, so this
                // fills the slot silently rather than adding a second
                // diagnostic about the same keystroke.
                let expr = match node.nth_node(0) {
                    Some(operand) => self.lower_expression(operand),
                    None => self.create_error_expr(node),
                };
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::ArithMode { mode, expr },
                })
            }
            SyntaxKind::Identifier => {
                let ident_id = self.lower_identifier(node);
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::Identifier(ident_id),
                })
            }
            _ => {
                self.push_error(
                    node,
                    format!("Unexpected expression node kind '{:?}'", node.kind),
                );
                self.create_error_expr(node)
            }
        }
    }

    /// Lowers a `TypeQualifiedName` (`alias :: name`) standing in **expression**
    /// position as a `TypeMemberAccess`, matching `builder.rs`.
    ///
    /// The new grammar groups `a::B` into a single `TypeQualifiedName` node,
    /// whereas the legacy tree-sitter grammar nests it as a
    /// `type_member_access_expression` whose base is the `a` identifier. To keep
    /// the arena byte-identical, `a::B` in expression position lowers to
    /// `TypeMemberAccess { expr: Identifier(a), name: B }`. Alloc order mirrors
    /// the legacy CST walk: the alias identifier expression first (its `Ident`
    /// then its `ExprData`), then the `name` identifier, then the
    /// `TypeMemberAccess` expression. The base expression's location spans only
    /// the alias, and the access spans the whole node.
    fn lower_qualified_name_expression(&mut self, node: &SyntaxNode) -> ExprId {
        let location = node.loc;
        let mut idents = node.children_of(SyntaxKind::Identifier);
        // guaranteed: `name_expr` parses the alias via `identifier`, which always
        // completes an `Identifier` node (even on its error path), before the `::`.
        let alias_node = idents.next().expect("qualified name has an alias");
        // The trailing name comes from `simple_name`, whose error path completes
        // no node (`a::` with nothing after). Use the alias node's location for
        // the synthesized `<error>` placeholder so lowering stays total (§8).
        let name_node = idents.next();

        let alias_ident = self.lower_identifier(alias_node);
        let base = self.arena.exprs.alloc(ExprData {
            location: alias_node.loc,
            kind: Expr::Identifier(alias_ident),
        });
        let name = match name_node {
            Some(name_node) => self.lower_identifier(name_node),
            None => {
                self.push_error(node, "Qualified name is missing a name".to_string());
                self.error_ident(location)
            }
        };
        self.arena.exprs.alloc(ExprData {
            location,
            kind: Expr::TypeMemberAccess { expr: base, name },
        })
    }

    /// Mirrors `Builder::build_function_call_expression`. Alloc order: the
    /// function expression, then, **for each argument**, if a `name :` prefix is
    /// present its `_name` is built **as an expression** (allocating an
    /// `Identifier` and its `ExprData`) before the argument expression; finally
    /// the type-parameter identifiers and the `ExprData`.
    ///
    /// The grammar emits, for a named argument, the name `_name` node and then the
    /// argument expression node, in that order; our CST keeps both as sibling node
    /// children. We pair them by walking the children: a name node immediately
    /// preceding an argument that has a `:` between them is the argument name.
    fn lower_function_call_expression(&mut self, node: &SyntaxNode) -> ExprId {
        let location = node.loc;
        // guaranteed: the postfix `function_call` rule completes this node only
        // after its callee operand `lhs`, so the function node is always present.
        let function_node = node.nth_node(0).expect("call has a function expression");
        let function = self.lower_expression(function_node);

        let mut args: Vec<(Option<IdentId>, ExprId)> = Vec::new();
        let mut pending_name: Option<IdentId> = None;

        for (child, is_name) in self.call_argument_children(node) {
            if is_name {
                let expr_id = self.lower_expression(child);
                if let Expr::Identifier(ident_id) = self.arena[expr_id].kind {
                    pending_name = Some(ident_id);
                }
            } else {
                let expr_id = self.lower_expression(child);
                let name = pending_name.take();
                args.push((name, expr_id));
            }
        }

        // The current grammar never emits a `type_parameters` field on a call, so
        // this list is always empty; kept to mirror `builder.rs`'s shape.
        let type_params = Vec::new();

        self.arena.exprs.alloc(ExprData {
            location,
            kind: Expr::FunctionCall {
                function,
                type_params,
                args,
            },
        })
    }

    /// Mirrors `Builder::build_struct_expression`. Alloc order: the struct name
    /// identifier, then **for each field** the field-name `_name` built **as an
    /// expression** (allocating an `Identifier` and its `ExprData`) followed by
    /// the field value expression; finally the `ExprData`.
    fn lower_struct_expression(&mut self, node: &SyntaxNode) -> ExprId {
        let location = node.loc;
        let name = self.lower_name_or_error(self.struct_expr_name(node), node);

        let mut fields: Vec<(IdentId, ExprId)> = Vec::new();
        let mut pending_name: Option<IdentId> = None;

        for (child, is_field_name) in self.struct_field_children(node) {
            if is_field_name {
                let expr_id = self.lower_expression(child);
                if let Expr::Identifier(ident_id) = self.arena[expr_id].kind {
                    pending_name = Some(ident_id);
                }
            } else {
                let expr_id = self.lower_expression(child);
                // A well-formed struct literal always has a `field_name :` before
                // each value, so `pending_name` is set. On a malformed
                // error-recovery tree it may be absent; we drop the orphaned value
                // rather than panic, keeping `parse` total (design §8).
                if let Some(field_name) = pending_name.take() {
                    fields.push((field_name, expr_id));
                }
            }
        }

        self.arena.exprs.alloc(ExprData {
            location,
            kind: Expr::StructLiteral { name, fields },
        })
    }

    /// Mirrors `Builder::build_binary_expression`: **left, then right**; the
    /// operator token is mapped to `OperatorKind` but not allocated.
    fn lower_binary_expression(&mut self, node: &SyntaxNode) -> ExprId {
        let location = node.loc;
        let mut children = node.node_children();
        // guaranteed: the Pratt loop folds an already-parsed `lhs` into the
        // binary node, so the left operand node is always present.
        let left_node = children.next().expect("binary has a left operand");
        let left = self.lower_expression(left_node);
        let op = self.binary_operator(node);
        // The right operand follows the operator; an EOF-truncated `a +` leaves
        // no node, so fall back to an `<error>` expression (design §8).
        let right = self.lower_expression_or_error(children.next(), node);

        self.arena.exprs.alloc(ExprData {
            location,
            kind: Expr::Binary { left, right, op },
        })
    }

    /// Maps a `binary_expression`'s operator token to `OperatorKind`, mirroring
    /// `Builder::build_binary_expression`'s match. An unrecognized operator
    /// records an error and falls back to `Add`, as `builder.rs` does.
    fn binary_operator(&mut self, node: &SyntaxNode) -> OperatorKind {
        let op_token = node.first_token_of_any(&BINARY_OPERATOR_TOKENS);
        match op_token.map(|t| t.kind) {
            Some(SyntaxKind::StarStar) => OperatorKind::Pow,
            Some(SyntaxKind::AmpAmp) => OperatorKind::And,
            Some(SyntaxKind::PipePipe) => OperatorKind::Or,
            Some(SyntaxKind::Plus) => OperatorKind::Add,
            Some(SyntaxKind::Minus) => OperatorKind::Sub,
            Some(SyntaxKind::Star) => OperatorKind::Mul,
            Some(SyntaxKind::Slash) => OperatorKind::Div,
            Some(SyntaxKind::Percent) => OperatorKind::Mod,
            Some(SyntaxKind::Lt) => OperatorKind::Lt,
            Some(SyntaxKind::Le) => OperatorKind::Le,
            Some(SyntaxKind::EqEq) => OperatorKind::Eq,
            Some(SyntaxKind::Ne) => OperatorKind::Ne,
            Some(SyntaxKind::Ge) => OperatorKind::Ge,
            Some(SyntaxKind::Gt) => OperatorKind::Gt,
            Some(SyntaxKind::Shl) => OperatorKind::Shl,
            Some(SyntaxKind::Shr) => OperatorKind::Shr,
            Some(SyntaxKind::Caret) => OperatorKind::BitXor,
            Some(SyntaxKind::Amp) => OperatorKind::BitAnd,
            Some(SyntaxKind::Pipe) => OperatorKind::BitOr,
            _ => {
                self.push_error(node, "Unexpected binary operator".to_string());
                OperatorKind::Add
            }
        }
    }

    /// Mirrors `Builder::build_literal`. Array literals lower each element
    /// expression in order; bool/string/number store the raw source text (string
    /// includes the quotes, number includes a leading `-`); unit allocs a
    /// `UnitLiteral`.
    fn lower_literal(&mut self, node: &SyntaxNode) -> ExprId {
        let location = node.loc;
        match node.kind {
            SyntaxKind::ArrayLiteral => {
                let elem_nodes: Vec<&SyntaxNode> = node.node_children().collect();
                let elements: Vec<ExprId> = elem_nodes
                    .into_iter()
                    .map(|elem| self.lower_expression(elem))
                    .collect();
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::ArrayLiteral { elements },
                })
            }
            SyntaxKind::ArrayRepeat => {
                // guaranteed: `array_literal` opens a repeat only after parsing
                // its value; the count may be missing from a truncated `[v;`,
                // so it falls back to an `<error>` expression (design §8).
                let value = self.lower_expression_or_error(node.nth_node(0), node);
                let count = self.lower_expression_or_error(node.nth_node(1), node);
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::ArrayRepeat { value, count },
                })
            }
            SyntaxKind::BoolLiteral => {
                let text = node.text(self.src);
                let value = match text {
                    "true" => true,
                    "false" => false,
                    _ => {
                        self.push_error(node, format!("Unexpected boolean literal value '{text}'"));
                        false
                    }
                };
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::BoolLiteral { value },
                })
            }
            SyntaxKind::StringLiteral => {
                let value = node.text(self.src).to_string();
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::StringLiteral { value },
                })
            }
            SyntaxKind::NumberLiteral => {
                // Read the `Number` token, not the node span: a malformed literal
                // (`16i64`, `1_000`) also holds the glued tail the grammar
                // consumed with its diagnostic, and the value must stay the
                // digits alone so the range check and codegen can parse it.
                let value = match node.child_token(SyntaxKind::Number) {
                    Some(token) => token.text(self.src).to_string(),
                    // `number_literal` always bumps a `Number` first, so this
                    // arm is unreachable; lowering stays total regardless. The
                    // placeholder is `"0"` rather than `""` because every
                    // consumer parses this string, and an unparseable one is
                    // reported as "out of range" or trips a codegen invariant.
                    None => "0".to_string(),
                };
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::NumberLiteral { value },
                })
            }
            SyntaxKind::UnitLiteral => self.arena.exprs.alloc(ExprData {
                location,
                kind: Expr::UnitLiteral,
            }),
            _ => {
                self.push_error(node, format!("Unexpected literal type '{:?}'", node.kind));
                self.arena.exprs.alloc(ExprData {
                    location,
                    kind: Expr::UnitLiteral,
                })
            }
        }
    }

    /// Mirrors `Builder::build_type`, dispatching on node kind. Primitive type
    /// keywords map to `SimpleTypeKind`; arrays lower **element then length**;
    /// generics lower the base identifier then the argument identifiers; qualified
    /// names lower alias then name; a bare `identifier` is a `Custom` type.
    #[allow(clippy::too_many_lines)]
    fn lower_type(&mut self, node: &SyntaxNode) -> TypeId {
        let location = node.loc;
        match node.kind {
            SyntaxKind::TypeUnit => self.alloc_simple_type(location, SimpleTypeKind::Unit),
            SyntaxKind::TypeBool => self.alloc_simple_type(location, SimpleTypeKind::Bool),
            SyntaxKind::TypeI8 => self.alloc_simple_type(location, SimpleTypeKind::I8),
            SyntaxKind::TypeI16 => self.alloc_simple_type(location, SimpleTypeKind::I16),
            SyntaxKind::TypeI32 => self.alloc_simple_type(location, SimpleTypeKind::I32),
            SyntaxKind::TypeI64 => self.alloc_simple_type(location, SimpleTypeKind::I64),
            SyntaxKind::TypeI128 => self.alloc_simple_type(location, SimpleTypeKind::I128),
            SyntaxKind::TypeU8 => self.alloc_simple_type(location, SimpleTypeKind::U8),
            SyntaxKind::TypeU16 => self.alloc_simple_type(location, SimpleTypeKind::U16),
            SyntaxKind::TypeU32 => self.alloc_simple_type(location, SimpleTypeKind::U32),
            SyntaxKind::TypeU64 => self.alloc_simple_type(location, SimpleTypeKind::U64),
            SyntaxKind::TypeU128 => self.alloc_simple_type(location, SimpleTypeKind::U128),
            SyntaxKind::TypeArray => {
                // The element type comes from `array_type`'s `type_(p)`, whose
                // error path (`[` with no following type, e.g. `[ = 0`) completes
                // no node. Synthesize a `Unit` element type so lowering stays
                // total (design §8); valid arrays always carry the element, so
                // this never perturbs valid-input arenas.
                let element = match self.first_type_child(node) {
                    Some(element_node) => self.lower_type(element_node),
                    None => {
                        self.push_error(node, "Array type is missing an element type".to_string());
                        self.alloc_simple_type(location, SimpleTypeKind::Unit)
                    }
                };
                // The grammar accepts `[T]` so that the parse recovers, but an
                // array type has a length and `[T]` is not one. It is reported
                // here; the `UnitLiteral` size keeps lowering total, and is the
                // sentinel later phases read as "already diagnosed", which is
                // only true because of this error (#385). A type with no
                // element either was reported above, and `[T;]` by the grammar,
                // at the expression its `;` promises; one message is enough.
                let has_element = self.first_type_child(node).is_some();
                let has_separator = node.first_token_of_any(&[SyntaxKind::Semi]).is_some();
                let size = match self.array_length(node) {
                    Some(length_node) => self.lower_expression(length_node),
                    None => {
                        if has_element && !has_separator {
                            self.push_error(
                                node,
                                "Array type is missing its length: an array type is written \
                                 `[T; N]` with a positive length, such as `[i32; 4]`"
                                    .to_string(),
                            );
                        }
                        self.arena.exprs.alloc(ExprData {
                            location,
                            kind: Expr::UnitLiteral,
                        })
                    }
                };
                self.arena.types.alloc(TypeData {
                    location,
                    kind: TypeNode::Array { element, size },
                })
            }
            SyntaxKind::GenericName => {
                // guaranteed: a `GenericName` node is only ever completed by the
                // grammar's generic-name path, which emits the base `identifier`
                // and the `type_argument_list` before completing, so both are
                // always present. The base still routes through the total
                // name-or-error helper for uniformity.
                let base = self.lower_name_or_error(self.first_identifier(node), node);
                let arg_list = node
                    .child(SyntaxKind::TypeArgumentList)
                    .expect("generic name has a type-argument list");
                // Mirrors `builder.rs`'s `generic_type` arm, which calls
                // `build_identifier` on each `type` argument — so each parameter
                // is recorded as an *identifier* carrying the type argument's raw
                // source text (e.g. `i32`, `ns::String`), regardless of the
                // argument's actual node kind. The `TypeArgumentList` node holds
                // one type node per argument (`TypeI32`, `TypeQualifiedName`, …);
                // we lower each as an identifier.
                let arg_nodes: Vec<&SyntaxNode> = arg_list.node_children().collect();
                let params: Vec<IdentId> = arg_nodes
                    .into_iter()
                    .map(|param| self.lower_identifier(param))
                    .collect();
                self.arena.types.alloc(TypeData {
                    location,
                    kind: TypeNode::Generic { base, params },
                })
            }
            SyntaxKind::TypeQualifiedName => {
                // `name` emits one child per `::`-separated segment: every segment
                // but the last is a namespace qualifier, the last is the leaf type.
                // A valid path has at least two segments (a bare type lowers to
                // `Custom`), so the leaf is the final segment and the qualifier is
                // everything before it.
                //
                // The leaf is usually an `Identifier`, but the grammar also accepts
                // a `generic_name` (`lib::geom::Point i32'`) in this position. Its
                // base identifier is what names the leaf type; the type arguments
                // are not a supported feature in a qualified type and are dropped,
                // but the base must be kept so the path the user wrote is preserved
                // rather than the qualifier being mis-reported as the whole path.
                // Every node-child is walked in source order (not only the
                // `Identifier` ones) so a `generic_name` leaf is not silently
                // skipped.
                let mut segments: Vec<IdentId> = node
                    .node_children()
                    .filter_map(|seg| self.qualified_segment_ident(seg))
                    .collect();
                // The leaf comes from `qualified_simple_name`, whose error path
                // completes no node; synthesize an `<error>` ident so lowering
                // stays total (design §8) without perturbing valid-input arenas.
                let name = match segments.pop() {
                    Some(name) if !segments.is_empty() => name,
                    _ => {
                        self.push_error(node, "Qualified name is missing a name".to_string());
                        self.error_ident(location)
                    }
                };
                self.arena.types.alloc(TypeData {
                    location,
                    kind: TypeNode::Qualified {
                        qualifier: segments,
                        name,
                    },
                })
            }
            SyntaxKind::TypeFn => {
                // The parameter types are the node children of the
                // `argument_list`, one per parameter. A function type keeps
                // each parameter's type and drops a name written beside it
                // (`fn(left: i32, right: i32) -> i32`): the name documents the
                // parameter and is no part of the type.
                let param_nodes: Vec<&SyntaxNode> = node
                    .child(SyntaxKind::ArgumentList)
                    .map(|list| list.node_children().collect())
                    .unwrap_or_default();
                let params: Vec<TypeId> = param_nodes
                    .into_iter()
                    .map(|param| self.lower_fn_type_parameter(param))
                    .collect();
                let ret = self
                    .function_return_type(node)
                    .map(|ret_node| self.lower_type(ret_node));
                self.arena.types.alloc(TypeData {
                    location,
                    kind: TypeNode::Function { params, ret },
                })
            }
            SyntaxKind::Identifier => {
                let ident_id = self.lower_identifier(node);
                self.arena.types.alloc(TypeData {
                    location,
                    kind: TypeNode::Custom(ident_id),
                })
            }
            _ => {
                self.push_error(node, format!("Unexpected type '{:?}'", node.kind));
                self.arena.types.alloc(TypeData {
                    location,
                    kind: TypeNode::Simple(SimpleTypeKind::Unit),
                })
            }
        }
    }

    /// Allocates a primitive `Simple` type at `location`.
    fn alloc_simple_type(&mut self, location: Location, kind: SimpleTypeKind) -> TypeId {
        self.arena.types.alloc(TypeData {
            location,
            kind: TypeNode::Simple(kind),
        })
    }

    /// The `name : type` binding's type, lowered; or a unit placeholder when the
    /// type is missing (a malformed error-recovery node). Keeps lowering total.
    fn lower_type_after_colon_or_unit(&mut self, node: &SyntaxNode, location: Location) -> TypeId {
        match self.first_type_child(node) {
            Some(type_node) => self.lower_type(type_node),
            None => self.alloc_simple_type(location, SimpleTypeKind::Unit),
        }
    }

    /// The type of one parameter of a function type (`fn(i32, flag: bool)`).
    ///
    /// A named or ignored parameter contributes the type after its `:`. `self`
    /// names the receiver of a method, which a function type does not have, so
    /// it is reported and stands as the unit type to keep the parameter count
    /// the source wrote.
    fn lower_fn_type_parameter(&mut self, node: &SyntaxNode) -> TypeId {
        match node.kind {
            SyntaxKind::ArgumentDeclaration | SyntaxKind::IgnoreArgument => {
                self.lower_type_after_colon_or_unit(node, node.loc)
            }
            SyntaxKind::SelfReference => {
                self.push_error(
                    node,
                    "A function type has no `self` parameter: `self` is the receiver of a method, \
                     so write the receiver's type instead"
                        .to_string(),
                );
                self.alloc_simple_type(node.loc, SimpleTypeKind::Unit)
            }
            _ => self.lower_type(node),
        }
    }

    /// The `… = value` binding's initializer, lowered; or a unit-literal
    /// placeholder when the value is missing. Keeps lowering total.
    fn lower_value_after_eq_or_unit(&mut self, node: &SyntaxNode, location: Location) -> ExprId {
        match self.value_expression_child(node) {
            Some(value_node) => self.lower_expression(value_node),
            None => self.arena.exprs.alloc(ExprData {
                location,
                kind: Expr::UnitLiteral,
            }),
        }
    }

    /// Mirrors `Builder::build_identifier`: alloc an `Ident` carrying the node's
    /// location and its raw source text.
    fn lower_identifier(&mut self, node: &SyntaxNode) -> IdentId {
        let location = node.loc;
        let name = node.text(self.src).to_string();
        self.arena.idents.alloc(Ident { location, name })
    }

    /// Lowers one `::`-separated segment of a `TypeQualifiedName` to its name
    /// ident. A segment is normally an `Identifier`; the grammar also accepts a
    /// `GenericName` (`lib::geom::Point i32'`) here. Generic type arguments are not
    /// a supported feature in a qualified type, so a `GenericName` segment is
    /// rejected with a clear diagnostic at its own span — but its base identifier
    /// is still returned so the segment list reflects the leaf the user wrote
    /// (`lib::geom::Point`) rather than dropping it and mis-reporting the qualifier
    /// as the whole path. Returns `None` for any other child kind so the segment
    /// list stays exactly the named segments.
    fn qualified_segment_ident(&mut self, node: &SyntaxNode) -> Option<IdentId> {
        match node.kind {
            SyntaxKind::Identifier => Some(self.lower_identifier(node)),
            SyntaxKind::GenericName => {
                self.push_error(
                    node,
                    "generic type arguments are not supported in a qualified type"
                        .to_string(),
                );
                Some(self.lower_name_or_error(self.first_identifier(node), node))
            }
            _ => None,
        }
    }

    /// The location spanning the whole source, matching tree-sitter's root node.
    ///
    /// Tree-sitter's `source_file` node always covers the entire input, including
    /// any trailing trivia (e.g. a final newline), so the legacy `Builder`'s
    /// `SourceFileData.location` does too. Our `SourceFile` CST node, by contrast,
    /// spans only its first..last non-trivia descendant. To keep the arena
    /// byte-identical we recompute the file location from the raw source: bytes
    /// `0..len`, line/column `1`-based with the column counted in bytes and reset
    /// after each `\n` — the same convention the lexer uses.
    #[allow(clippy::cast_possible_truncation)]
    fn whole_source_location(&self) -> Location {
        let mut line = 1u32;
        let mut column = 1u32;
        for &byte in self.src.as_bytes() {
            if byte == b'\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        let len = self.src.len() as u32;
        Location::new(0, len, 1, 1, line, column)
    }

    // -- CST navigation helpers (replace tree-sitter field-name lookups)

    /// The first direct `Identifier` child of `node`, if any.
    ///
    /// Every grammar rule that requires a name parses it via `types::identifier`,
    /// which always completes an `Identifier` node (even on its error path), so
    /// for valid input this is always `Some`. It is an `Option` so callers stay
    /// total against any future rule that could omit it (design §8).
    fn first_identifier<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        node.child(SyntaxKind::Identifier)
    }

    /// Lowers `name` (the result of [`Self::first_identifier`]) to an `Ident`, or
    /// synthesizes an `<error>` placeholder ident located at `parent` when the
    /// name child is absent. Keeps name lowering total without perturbing
    /// valid-input arenas (valid CSTs always carry the name).
    fn lower_name_or_error(&mut self, name: Option<&SyntaxNode>, parent: &SyntaxNode) -> IdentId {
        match name {
            Some(name) => self.lower_identifier(name),
            None => {
                self.push_error(parent, "Definition is missing a name".to_string());
                self.error_ident(parent.loc)
            }
        }
    }

    /// The type node in a binding: the node child immediately after the first `:`
    /// token (`name : type` in `struct_field`, `argument_declaration`,
    /// `ignore_argument`, `constant_definition`, `variable_definition_statement`,
    /// `type_definition_statement`). When there is no `:` — the `array_type`
    /// element, spelled directly after `[` — it is the first node child instead.
    /// Anchoring on `:` matters: a bare-`identifier` name is indistinguishable
    /// from an `identifier`-as-custom-type by kind alone, so the `:` separator is
    /// what tells them apart (design §7).
    fn first_type_child<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        self.node_after_token(node, SyntaxKind::Colon)
            .or_else(|| node.node_children().next())
    }

    /// The initializer expression in a `… = value` binding: the node child
    /// immediately after the `=` token (`constant_definition`,
    /// `variable_definition_statement`). Anchoring on `=` is required because the
    /// preceding type may itself be a bare `identifier` node, which shares a kind
    /// with an identifier expression.
    fn value_expression_child<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        self.node_after_token(node, SyntaxKind::Eq)
    }

    /// The return type of a function/external-function/function-type node: the
    /// node child immediately after the `->` arrow token (`None` when there is no
    /// declared return).
    fn function_return_type<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        self.node_after_token(node, SyntaxKind::Arrow)
    }

    /// The body block of a function definition: the trailing `_block` child (a
    /// plain `Block` or a non-det block).
    fn function_body<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        node.node_children()
            .filter(|n| is_block_node(n.kind))
            .last()
    }

    /// The optional loop condition expression: an expression child preceding the
    /// loop body block.
    fn loop_condition<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        node.node_children().find(|n| is_expression_node(n.kind))
    }

    /// The loop body block: the trailing `_block` child.
    fn loop_body<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        node.node_children()
            .filter(|n| is_block_node(n.kind))
            .last()
    }

    /// The condition expressions of an `if` chain, in source order: `cond0` for
    /// the head `if`, then one per `else if`. Paired positionally with the arm
    /// blocks from [`Self::if_arm_blocks`] to reconstruct the nested arms.
    fn if_conditions<'n>(&self, node: &'n SyntaxNode) -> Vec<&'n SyntaxNode> {
        node.node_children()
            .filter(|n| is_expression_node(n.kind))
            .collect()
    }

    /// The arm blocks of an `if` chain, in source order: one block per condition
    /// (`if` / `else if`), followed by an optional final block for a bare `else`.
    /// So a block beyond the condition count is the bare-`else` arm; the caller
    /// pairs the first `conditions.len()` blocks with the conditions and treats
    /// any remaining block as the `else`.
    fn if_arm_blocks<'n>(&self, node: &'n SyntaxNode) -> Vec<&'n SyntaxNode> {
        node.node_children()
            .filter(|n| is_block_node(n.kind))
            .collect()
    }

    /// The member/type-member access name, lowered; or an `<error>` placeholder
    /// when the name is absent.
    ///
    /// The name is the `_simple_name` child after the `.`/`::` accessor token. On
    /// a malformed access (`a.`, `a::` with nothing after the accessor) the
    /// grammar's `simple_name` error path completes no `Identifier`, so the child
    /// is genuinely absent; we synthesize an `<error>` ident and record an error
    /// rather than panic (design §8). A well-formed access always has the name, so
    /// this never perturbs valid-input arenas.
    fn member_name_or_error(&mut self, node: &SyntaxNode) -> IdentId {
        let name_node = self
            .node_after_token(node, SyntaxKind::Dot)
            .or_else(|| self.node_after_token(node, SyntaxKind::ColonColon));
        match name_node {
            Some(name_node) => self.lower_identifier(name_node),
            None => {
                self.push_error(node, "Member access is missing a name".to_string());
                self.error_ident(node.loc)
            }
        }
    }

    /// The array type's length expression: the node child after the `;`
    /// separator. Optional in the grammar (`[T]` has none).
    fn array_length<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        self.node_after_token(node, SyntaxKind::Semi)
    }

    /// The struct-expression name node: the first node child, which the grammar
    /// (`name_atom`) always spells before the `{`. An `Option` for totality; valid
    /// struct literals always carry the name.
    fn struct_expr_name<'n>(&self, node: &'n SyntaxNode) -> Option<&'n SyntaxNode> {
        node.node_children().next()
    }

    /// The first direct child *node* appearing immediately after the first
    /// occurrence of token `kind` among `node`'s direct children (skipping
    /// trivia). Returns `None` if the token is absent or no node follows it.
    fn node_after_token<'n>(
        &self,
        node: &'n SyntaxNode,
        kind: SyntaxKind,
    ) -> Option<&'n SyntaxNode> {
        use crate::syntax_tree::SyntaxElement;
        let mut after = false;
        for element in &node.children {
            match element {
                SyntaxElement::Token(t) if t.kind == kind => after = true,
                SyntaxElement::Node(n) if after => return Some(n),
                _ => {}
            }
        }
        None
    }

    /// Pairs each call-argument child with whether it is an argument *name*.
    ///
    /// The grammar emits, per argument, an optional `_name` (followed by `:`) and
    /// then the argument expression. The function expression is the first child
    /// and is skipped here. A child is an argument name iff a `:` token follows it
    /// among the node's direct children — i.e. it occupies the `name :` slot.
    fn call_argument_children<'n>(&self, node: &'n SyntaxNode) -> Vec<(&'n SyntaxNode, bool)> {
        let arg_children: Vec<&SyntaxNode> = node.node_children().skip(1).collect();
        self.tag_name_value_pairs(node, &arg_children)
    }

    /// Pairs each struct-field child with whether it is a *field name*. Each field
    /// is `field_name : field_value`; a child is a field name iff a `:` follows it
    /// among the node's direct children. The struct name (first child) is skipped.
    fn struct_field_children<'n>(&self, node: &'n SyntaxNode) -> Vec<(&'n SyntaxNode, bool)> {
        let field_children: Vec<&SyntaxNode> = node.node_children().skip(1).collect();
        self.tag_name_value_pairs(node, &field_children)
    }

    /// Tags each of `children` (a subset of `node`'s child nodes) with whether it
    /// is immediately followed by a `:` token in `node`'s child sequence, marking
    /// it as a name in a `name : value` pair.
    fn tag_name_value_pairs<'n>(
        &self,
        node: &'n SyntaxNode,
        children: &[&'n SyntaxNode],
    ) -> Vec<(&'n SyntaxNode, bool)> {
        children
            .iter()
            .map(|&child| (child, self.followed_by_colon(node, child)))
            .collect()
    }

    /// Whether the child node `child` is immediately followed by a `:` token
    /// among `node`'s direct children (the only intervening elements being
    /// trivia).
    fn followed_by_colon(&self, node: &SyntaxNode, child: &SyntaxNode) -> bool {
        use crate::syntax_tree::SyntaxElement;
        let mut seen = false;
        for element in &node.children {
            match element {
                SyntaxElement::Node(n) => {
                    if seen {
                        return false;
                    }
                    if std::ptr::eq(n, child) {
                        seen = true;
                    }
                }
                SyntaxElement::Token(t) => {
                    if t.kind.is_trivia() {
                        continue;
                    }
                    if seen {
                        return t.kind == SyntaxKind::Colon;
                    }
                }
            }
        }
        false
    }

    /// The visibility of `node`: `Public` iff a `Visibility` child is present,
    /// else the default (`Private`). Mirrors `Builder::get_visibility`.
    fn visibility(&self, node: &SyntaxNode) -> Visibility {
        if node.child(SyntaxKind::Visibility).is_some() {
            Visibility::Public
        } else {
            Visibility::default()
        }
    }

    /// Records a lowering error at `node`'s location. Lowering errors only arise
    /// from malformed dispatch; valid sources produce none.
    fn push_error(&mut self, node: &SyntaxNode, message: String) {
        self.errors.push(ParseError {
            span: node.loc,
            message,
        });
    }
}

/// The binary-operator token kinds, in the order `binary_operator` matches them.
const BINARY_OPERATOR_TOKENS: [SyntaxKind; 19] = [
    SyntaxKind::StarStar,
    SyntaxKind::AmpAmp,
    SyntaxKind::PipePipe,
    SyntaxKind::Plus,
    SyntaxKind::Minus,
    SyntaxKind::Star,
    SyntaxKind::Slash,
    SyntaxKind::Percent,
    SyntaxKind::Lt,
    SyntaxKind::Le,
    SyntaxKind::EqEq,
    SyntaxKind::Ne,
    SyntaxKind::Ge,
    SyntaxKind::Gt,
    SyntaxKind::Shl,
    SyntaxKind::Shr,
    SyntaxKind::Caret,
    SyntaxKind::Amp,
    SyntaxKind::Pipe,
];

/// Whether `kind` is a prefix-unary operator node (`!`, `-`, `~`).
fn is_unary_operator_node(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::UnaryNot | SyntaxKind::UnaryMinus | SyntaxKind::UnaryBitnot
    )
}

/// Whether `kind` is a `_block` node (a plain block or a non-det block).
fn is_block_node(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::Block
            | SyntaxKind::AssumeBlock
            | SyntaxKind::ForallBlock
            | SyntaxKind::ExistsBlock
            | SyntaxKind::UniqueBlock
    )
}

/// Whether `kind` is an expression node kind.
fn is_expression_node(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::BinaryExpression
            | SyntaxKind::CastExpression
            | SyntaxKind::PrefixUnaryExpression
            | SyntaxKind::ParenthesizedExpression
            | SyntaxKind::FunctionCallExpression
            | SyntaxKind::ArrayIndexAccessExpression
            | SyntaxKind::MemberAccessExpression
            | SyntaxKind::TypeMemberAccessExpression
            | SyntaxKind::StructExpression
            | SyntaxKind::ArrayLiteral
            | SyntaxKind::ArrayRepeat
            | SyntaxKind::BoolLiteral
            | SyntaxKind::StringLiteral
            | SyntaxKind::NumberLiteral
            | SyntaxKind::UnitLiteral
            | SyntaxKind::UzumakiKeyword
            | SyntaxKind::ArithModeExpression
            | SyntaxKind::Identifier
            | SyntaxKind::GenericName
            | SyntaxKind::TypeQualifiedName
    )
}

#[cfg(test)]
mod tests {
    //! Direct lowering tests: drive the public [`crate::parse`] pipeline and
    //! assert on the resulting [`AstArena`] so most match arms in this module
    //! execute. Sources are kept compact (one line) per the unit-test
    //! convention; assertions check structural facts (Def/Stmt/Expr/Type kinds,
    //! names, counts, visibility) rather than golden trees.

    use crate::parse;
    use inference_ast::arena::AstArena;
    use inference_ast::ids::{BlockId, DefId, ExprId, TypeId};
    use inference_ast::nodes::{
        ArgData, ArgKind, ArithMode, BlockKind, Def, Directive, Expr, OperatorKind, SimpleTypeKind,
        Stmt, TypeNode, UnaryOperatorKind, Visibility,
    };

    /// Parses `src`, asserts the parse produced no errors, and returns the arena.
    /// Used for the valid-input tests; resilience tests call [`parse`] directly.
    fn lower(src: &str) -> AstArena {
        let result = parse(src);
        assert!(
            result.errors.is_empty(),
            "unexpected parse errors for {src:?}: {:?}",
            result.errors
        );
        result.arena
    }

    /// The verbatim type-alias-rejection diagnostic, kept in sync with
    /// `grammar::items::TYPE_ALIAS_MESSAGE`. Duplicated rather than re-exported
    /// so a change to the user-facing wording must be a deliberate edit here.
    const TYPE_ALIAS_MESSAGE: &str =
        "type aliases are not supported; an alias declares a name no value can ever have, so the \
         declaration can only ever be unused — write the type it names at each use site: \
         `let n: i32 = 1;` rather than `type N = i32; let n: N = 1;`";

    /// Parses `src`, asserts the parse produced exactly `expected` (in source
    /// order), and returns the arena. Lowering runs over rejected constructs
    /// too, so this is how a construct the grammar refuses gets its lowered
    /// shape checked — and how a second, lowering-level diagnostic for the same
    /// input would be caught.
    fn lower_rejected(src: &str, expected: &[&str]) -> AstArena {
        let result = parse(src);
        assert_eq!(
            result
                .errors
                .iter()
                .map(|e| e.message.as_str())
                .collect::<Vec<_>>(),
            expected,
            "unexpected diagnostics for {src:?}"
        );
        result.arena
    }

    /// The single top-level definition's `kind`. Asserts exactly one source file
    /// with exactly one top-level def.
    fn single_def(arena: &AstArena) -> &Def {
        let files: Vec<_> = arena.source_files().collect();
        assert_eq!(files.len(), 1, "expected exactly one source file");
        let defs = &files[0].defs;
        assert_eq!(defs.len(), 1, "expected exactly one top-level def");
        &arena[defs[0]].kind
    }

    /// The body block ID of the single top-level function definition.
    fn fn_body(arena: &AstArena) -> BlockId {
        match single_def(arena) {
            Def::Function { body, .. } => *body,
            other => panic!("expected a function definition, got {other:?}"),
        }
    }

    /// The statements of the single top-level function's body block.
    fn fn_stmts(arena: &AstArena) -> Vec<&Stmt> {
        let body = fn_body(arena);
        arena[body].stmts.iter().map(|&s| &arena[s].kind).collect()
    }

    /// The single statement of the single top-level function's body.
    fn single_stmt(arena: &AstArena) -> &Stmt {
        let stmts = fn_stmts(arena);
        assert_eq!(stmts.len(), 1, "expected exactly one body statement");
        stmts[0]
    }

    /// The single expression-statement's expression `kind`. Many expression
    /// tests wrap the expression in `fn f() { <expr> }`.
    fn single_expr(arena: &AstArena) -> &Expr {
        match single_stmt(arena) {
            Stmt::Expr(expr_id) => &arena[*expr_id].kind,
            other => panic!("expected an expression statement, got {other:?}"),
        }
    }

    /// Reads a `TypeNode` by ID (keeps the match arms below readable).
    fn type_kind(arena: &AstArena, ty: TypeId) -> &TypeNode {
        &arena[ty].kind
    }

    /// The arguments of the single top-level `external fn` definition.
    fn extern_args(arena: &AstArena) -> &[ArgData] {
        match single_def(arena) {
            Def::ExternFunction { args, .. } => args,
            other => panic!("expected extern function, got {other:?}"),
        }
    }

    /// The `(is_mut, ty)` pair of each argument, in declaration order. Panics on
    /// any argument that is not `ArgKind::Named`, so a mutability assertion
    /// cannot silently pass on an argument that never carried the flag.
    fn named_args(args: &[ArgData]) -> Vec<(bool, TypeId)> {
        args.iter()
            .map(|arg| match &arg.kind {
                ArgKind::Named { is_mut, ty, .. } => (*is_mut, *ty),
                other => panic!("expected a named argument, got {other:?}"),
            })
            .collect()
    }

    /// The single nested statement inside an else-arm block. Used by the else-if
    /// chain tests to descend one nesting level at a time.
    fn nested_if(arena: &AstArena, block: BlockId) -> &Stmt {
        let stmts = &arena[block].stmts;
        assert_eq!(stmts.len(), 1, "expected exactly one nested statement");
        &arena[stmts[0]].kind
    }

    /// Asserts `condition` is an identifier expression named `name`.
    fn assert_cond_ident(arena: &AstArena, condition: ExprId, name: &str) {
        match &arena[condition].kind {
            Expr::Identifier(id) => assert_eq!(arena.ident_name(*id), name),
            other => panic!("expected identifier condition {name:?}, got {other:?}"),
        }
    }

    // -- Items

    #[test]
    fn lowers_function_without_return() {
        let arena = lower("fn f() { }");
        match single_def(&arena) {
            Def::Function {
                name,
                vis,
                type_params,
                args,
                returns,
                ..
            } => {
                assert_eq!(arena.ident_name(*name), "f");
                assert_eq!(*vis, Visibility::Private);
                assert!(type_params.is_empty());
                assert!(args.is_empty());
                assert!(returns.is_none());
            }
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_function_with_return_and_params() {
        let arena = lower("fn add(a: i32, b: i32) -> i32 { return a + b; }");
        match single_def(&arena) {
            Def::Function {
                name,
                args,
                returns,
                ..
            } => {
                assert_eq!(arena.ident_name(*name), "add");
                assert_eq!(args.len(), 2);
                let returns = returns.expect("declared return type");
                assert!(matches!(
                    arena[returns].kind,
                    TypeNode::Simple(SimpleTypeKind::I32)
                ));
                match &args[0].kind {
                    ArgKind::Named { name, ty, is_mut } => {
                        assert_eq!(arena.ident_name(*name), "a");
                        assert!(!is_mut);
                        assert!(matches!(
                            arena[*ty].kind,
                            TypeNode::Simple(SimpleTypeKind::I32)
                        ));
                    }
                    other => panic!("expected named arg, got {other:?}"),
                }
            }
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_mut_arg() {
        let arena = lower("fn f(mut x: i32) { }");
        match single_def(&arena) {
            Def::Function { args, .. } => match &args[0].kind {
                ArgKind::Named { is_mut, .. } => assert!(*is_mut),
                other => panic!("expected named mut arg, got {other:?}"),
            },
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_self_arg() {
        let arena = lower("fn f(self) { }");
        match single_def(&arena) {
            Def::Function { args, .. } => match &args[0].kind {
                ArgKind::SelfRef { is_mut } => assert!(!is_mut),
                other => panic!("expected self arg, got {other:?}"),
            },
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_mut_self_arg() {
        let arena = lower("fn f(mut self) { }");
        match single_def(&arena) {
            Def::Function { args, .. } => match &args[0].kind {
                ArgKind::SelfRef { is_mut } => assert!(*is_mut),
                other => panic!("expected mut self arg, got {other:?}"),
            },
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_ignored_arg() {
        let arena = lower("fn f(_: i32) { }");
        match single_def(&arena) {
            Def::Function { args, .. } => match &args[0].kind {
                ArgKind::Ignored { ty } => assert!(matches!(
                    type_kind(&arena, *ty),
                    TypeNode::Simple(SimpleTypeKind::I32)
                )),
                other => panic!("expected ignored arg, got {other:?}"),
            },
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_function_type_params() {
        // Type parameters are space-separated before the parameter list, each
        // marked with a trailing `'` (e.g. `fn foo T' U'(...)`), not
        // angle-bracketed. The `'` is a separate token, so the lowered `Ident`
        // carries just the bare name (`T`).
        let arena = lower("fn foo T'(a: i32) { }");
        match single_def(&arena) {
            Def::Function { type_params, .. } => {
                assert_eq!(type_params.len(), 1);
                assert_eq!(arena.ident_name(type_params[0]), "T");
            }
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_external_function() {
        let arena = lower("external fn ext(a: i32) -> i32;");
        match single_def(&arena) {
            Def::ExternFunction {
                name,
                vis,
                args,
                returns,
            } => {
                assert_eq!(arena.ident_name(*name), "ext");
                assert_eq!(*vis, Visibility::Private);
                assert_eq!(args.len(), 1);
                assert!(returns.is_some());
            }
            other => panic!("expected extern function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_mut_external_function_args() {
        // `mut` on an external parameter reaches `Def::ExternFunction`, for a
        // compound parameter and a scalar one alike. The type assertions pin
        // that the keyword does not displace the type: lowering anchors the
        // type on the `:`, and a `mut` before the name is exactly what could
        // break that anchoring.
        let arena = lower("external fn sort_pair(mut a: [i32; 2], mut n: i32);");
        let named = named_args(extern_args(&arena));
        assert_eq!(
            named.iter().map(|&(m, _)| m).collect::<Vec<_>>(),
            [true, true]
        );
        assert!(matches!(
            type_kind(&arena, named[0].1),
            TypeNode::Array { .. }
        ));
        assert!(matches!(
            type_kind(&arena, named[1].1),
            TypeNode::Simple(SimpleTypeKind::I32)
        ));
    }

    #[test]
    fn lowers_external_function_args_without_mut() {
        // Teeth for `lowers_mut_external_function_args`: the same declaration
        // without the keyword lowers to `is_mut: false`, so a lowering that
        // hardcoded the flag cannot pass both tests.
        let arena = lower("external fn sort_pair(a: [i32; 2], n: i32);");
        let named = named_args(extern_args(&arena));
        assert_eq!(
            named.iter().map(|&(m, _)| m).collect::<Vec<_>>(),
            [false, false]
        );
    }

    #[test]
    fn lowers_mut_external_function_args_in_spec() {
        // `spec` blocks accept `external fn`, so the flag must survive the extra
        // nesting. The mixed declaration also pins that mutability is recorded
        // per argument rather than per declaration.
        let arena = lower("spec S { external fn sort_pair(mut a: [i32; 2], n: i32); }");
        let Def::Spec { defs, .. } = single_def(&arena) else {
            panic!("expected a spec definition");
        };
        assert_eq!(defs.len(), 1);
        let Def::ExternFunction { args, .. } = &arena[defs[0]].kind else {
            panic!("expected an extern function inside the spec");
        };
        let named = named_args(args);
        assert_eq!(
            named.iter().map(|&(m, _)| m).collect::<Vec<_>>(),
            [true, false]
        );
    }

    #[test]
    fn a_rejected_mut_never_lowers_a_mutable_argument() {
        // The property later phases rely on: a `mut` the parser rejected must
        // not reach the AST as a mutability flag. Each source here is an
        // erroring program containing a `mut` in a position that qualifies no
        // binding; scanning every def in the arena — not just the top-level
        // ones — catches the spec-nested and method cases too.
        for src in [
            "external fn g(mut [i32; 2]);",
            "external fn e(mut i32);",
            "external fn f(mut _: i32);",
            "external fn n(mut Point);",
            "external fn j(mut a);",
            "fn h(mut [i32; 2]) { }",
            "fn i(mut _: i32) { }",
            "fn j(mut a) { }",
            "spec S { external fn m(mut _: i32); }",
            "struct S { fn m(mut [i32; 2]) { } }",
        ] {
            let result = parse(src);
            assert!(!result.errors.is_empty(), "{src:?} must still be rejected");

            for (_, def) in result.arena.defs.iter() {
                let args = match &def.kind {
                    Def::Function { args, .. } | Def::ExternFunction { args, .. } => args,
                    _ => continue,
                };
                for arg in args {
                    if let ArgKind::Named { is_mut: true, .. } = arg.kind {
                        panic!("{src:?} lowered a mutable argument from an erroring program");
                    }
                }
            }
        }
    }

    #[test]
    fn lowers_spec_with_nested_defs() {
        let arena = lower("spec S { fn f() { } }");
        match single_def(&arena) {
            Def::Spec { name, vis, defs } => {
                assert_eq!(arena.ident_name(*name), "S");
                assert_eq!(*vis, Visibility::Private);
                assert_eq!(defs.len(), 1);
                assert!(matches!(arena[defs[0]].kind, Def::Function { .. }));
            }
            other => panic!("expected spec, got {other:?}"),
        }
    }

    #[test]
    fn lowers_struct_fields_and_methods() {
        // Struct fields are `;`-terminated; methods follow the fields.
        let arena = lower("struct Point { x: i32; y: i32; fn m(self) { } }");
        match single_def(&arena) {
            Def::Struct {
                name,
                fields,
                methods,
                ..
            } => {
                assert_eq!(arena.ident_name(*name), "Point");
                assert_eq!(fields.len(), 2);
                assert_eq!(arena.ident_name(fields[0].name), "x");
                assert_eq!(arena.ident_name(fields[1].name), "y");
                assert_eq!(methods.len(), 1);
                assert_eq!(arena.def_name(methods[0]), "m");
            }
            other => panic!("expected struct, got {other:?}"),
        }
    }

    #[test]
    fn lowers_enum_variants() {
        let arena = lower("enum Color { Red, Green, Blue }");
        match single_def(&arena) {
            Def::Enum { name, variants, .. } => {
                assert_eq!(arena.ident_name(*name), "Color");
                let names: Vec<&str> = variants.iter().map(|&v| arena.ident_name(v)).collect();
                assert_eq!(names, ["Red", "Green", "Blue"]);
            }
            other => panic!("expected enum, got {other:?}"),
        }
    }

    #[test]
    fn lowers_const() {
        let arena = lower("const PI: i32 = 3;");
        match single_def(&arena) {
            Def::Constant {
                name, ty, value, ..
            } => {
                assert_eq!(arena.ident_name(*name), "PI");
                assert!(matches!(
                    arena[*ty].kind,
                    TypeNode::Simple(SimpleTypeKind::I32)
                ));
                assert!(matches!(arena[*value].kind, Expr::NumberLiteral { .. }));
            }
            other => panic!("expected constant, got {other:?}"),
        }
    }

    #[test]
    fn drops_rejected_type_alias() {
        // The grammar refuses `type` aliases and completes the node anyway, but
        // there is no AST form for one: lowering drops it, leaving the source
        // file with only the struct written after it, and adds no second
        // diagnostic. The sibling is the point — it pins that the file-level
        // filter drops the alias and nothing else, the way the spec and block
        // filters are pinned by the members they keep.
        let arena = lower_rejected("type Id = i32; struct P { x: i32; }", &[TYPE_ALIAS_MESSAGE]);
        let files: Vec<_> = arena.source_files().collect();
        assert_eq!(files.len(), 1, "expected exactly one source file");
        let kinds: Vec<_> = files[0].defs.iter().map(|d| &arena[*d].kind).collect();
        assert_eq!(
            kinds.len(),
            1,
            "only the struct must survive the alias, got {kinds:?}"
        );
        assert!(
            matches!(kinds[0], Def::Struct { .. }),
            "the surviving definition must be the struct, got {kinds:?}"
        );
    }

    #[test]
    fn drops_rejected_type_alias_in_a_spec() {
        // The spec body reaches the same production through the item dispatch,
        // and drops it through its own filter: the spec keeps its other member
        // and gains nothing for the alias.
        let arena = lower_rejected(
            "spec S { type T = u32; const a: i32 = 1; }",
            &[TYPE_ALIAS_MESSAGE],
        );
        match single_def(&arena) {
            Def::Spec { defs, .. } => {
                assert_eq!(defs.len(), 1, "only the const survives");
                assert!(matches!(arena[defs[0]].kind, Def::Constant { .. }));
            }
            other => panic!("expected spec, got {other:?}"),
        }
    }

    #[test]
    fn lowers_public_visibility() {
        let arena = lower("pub fn f() { }");
        match single_def(&arena) {
            Def::Function { vis, .. } => assert_eq!(*vis, Visibility::Public),
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_use_directive_path_form() {
        let arena = lower("use a::b::{ X, Y };");
        let files: Vec<_> = arena.source_files().collect();
        let directives = &files[0].directives;
        assert_eq!(directives.len(), 1);
        let Directive::Use(directive) = &directives[0];
        assert_eq!(directive.vis, Visibility::Private);
        assert!(directive.from.is_none());
        let segments: Vec<&str> = directive
            .segments
            .iter()
            .map(|&s| arena.ident_name(s))
            .collect();
        assert_eq!(segments, ["a", "b"]);
        let imported: Vec<&str> = directive
            .imported_types
            .iter()
            .map(|&t| arena.ident_name(t))
            .collect();
        assert_eq!(imported, ["X", "Y"]);
    }

    #[test]
    fn lowers_use_directive_from_simple_name() {
        let arena = lower("use { X, Y } from lib;");
        let files: Vec<_> = arena.source_files().collect();
        let Directive::Use(directive) = &files[0].directives[0];
        let from = directive.from.as_ref().expect("from module reference");
        let from_segments: Vec<&str> = from
            .segments
            .iter()
            .map(|&s| arena.ident_name(s))
            .collect();
        assert_eq!(from_segments, ["lib"]);
        assert!(directive.segments.is_empty());
        let imported: Vec<&str> = directive
            .imported_types
            .iter()
            .map(|&t| arena.ident_name(t))
            .collect();
        assert_eq!(imported, ["X", "Y"]);
    }

    #[test]
    fn lowers_use_directive_from_path() {
        let arena = lower("use { hash } from crypto::sha256;");
        let files: Vec<_> = arena.source_files().collect();
        let Directive::Use(directive) = &files[0].directives[0];
        assert_eq!(directive.vis, Visibility::Private);
        let from = directive.from.as_ref().expect("from module reference");
        let from_segments: Vec<&str> = from
            .segments
            .iter()
            .map(|&s| arena.ident_name(s))
            .collect();
        assert_eq!(from_segments, ["crypto", "sha256"]);
        assert!(directive.segments.is_empty());
        let imported: Vec<&str> = directive
            .imported_types
            .iter()
            .map(|&t| arena.ident_name(t))
            .collect();
        assert_eq!(imported, ["hash"]);
    }

    #[test]
    fn lowers_pub_use_path_form() {
        let arena = lower("pub use lib::arith;");
        let files: Vec<_> = arena.source_files().collect();
        let Directive::Use(directive) = &files[0].directives[0];
        assert_eq!(directive.vis, Visibility::Public);
        assert!(directive.from.is_none());
        let segments: Vec<&str> = directive
            .segments
            .iter()
            .map(|&s| arena.ident_name(s))
            .collect();
        assert_eq!(segments, ["lib", "arith"]);
        assert!(directive.imported_types.is_empty());
    }

    #[test]
    fn lowers_pub_use_braced_items() {
        let arena = lower("pub use a::b::{ X, Y };");
        let files: Vec<_> = arena.source_files().collect();
        let Directive::Use(directive) = &files[0].directives[0];
        assert_eq!(directive.vis, Visibility::Public);
        assert!(directive.from.is_none());
        let segments: Vec<&str> = directive
            .segments
            .iter()
            .map(|&s| arena.ident_name(s))
            .collect();
        assert_eq!(segments, ["a", "b"]);
        let imported: Vec<&str> = directive
            .imported_types
            .iter()
            .map(|&t| arena.ident_name(t))
            .collect();
        assert_eq!(imported, ["X", "Y"]);
    }

    #[test]
    fn lowers_pub_use_from_form() {
        // The leading `pub` must not perturb the segment/imported-type buckets:
        // the braced items are imports and the `from` clause carries the module
        // reference, exactly as without `pub`.
        let arena = lower("pub use { x } from M;");
        let files: Vec<_> = arena.source_files().collect();
        let Directive::Use(directive) = &files[0].directives[0];
        assert_eq!(directive.vis, Visibility::Public);
        let from = directive.from.as_ref().expect("from module reference");
        let from_segments: Vec<&str> = from
            .segments
            .iter()
            .map(|&s| arena.ident_name(s))
            .collect();
        assert_eq!(from_segments, ["M"]);
        assert!(directive.segments.is_empty());
        let imported: Vec<&str> = directive
            .imported_types
            .iter()
            .map(|&t| arena.ident_name(t))
            .collect();
        assert_eq!(imported, ["x"]);
    }

    // -- Use directives: #63 lowering matrix
    //
    // The smoke tests above lower one happy case per form (path-form braced,
    // from simple/path, and the three `pub` variants). This matrix adds the
    // brace-free *file* import form (absent above), the non-`pub` `vis = Private`
    // default across forms, and multi-/single-segment path lowering with the
    // exact segment vectors. The CST-shape and diagnostic assertions live in
    // `grammar.rs`.

    /// The single source file's single `UseDirective`. Asserts exactly one file
    /// with exactly one directive (the use forms under test never combine).
    fn single_use(arena: &AstArena) -> &inference_ast::nodes::UseDirective {
        let files: Vec<_> = arena.source_files().collect();
        assert_eq!(files.len(), 1, "expected exactly one source file");
        assert_eq!(
            files[0].directives.len(),
            1,
            "expected exactly one use directive"
        );
        let Directive::Use(directive) = &files[0].directives[0];
        directive
    }

    /// The `::`-joined segment names of a directive's path (file import path).
    fn segment_names(arena: &AstArena, directive: &inference_ast::nodes::UseDirective) -> Vec<String> {
        directive
            .segments
            .iter()
            .map(|&s| arena.ident_name(s).to_string())
            .collect()
    }

    #[test]
    fn lowers_bare_file_import_defaults_to_private() {
        // The brace-free single-segment file import `use math;` is the form the
        // path-form smoke test does not cover (it uses braces). `vis` defaults to
        // `Private`, there is no `from`, no imported items, and one segment.
        let arena = lower("use math;");
        let directive = single_use(&arena);
        assert_eq!(directive.vis, Visibility::Private);
        assert!(directive.from.is_none());
        assert!(directive.imported_types.is_empty());
        assert_eq!(segment_names(&arena, directive), ["math"]);
    }

    #[test]
    fn lowers_pub_bare_file_import_is_public() {
        // `pub use math;` — the re-exported file import. One public segment, no
        // braces, no `from`.
        let arena = lower("pub use math;");
        let directive = single_use(&arena);
        assert_eq!(directive.vis, Visibility::Public);
        assert!(directive.from.is_none());
        assert!(directive.imported_types.is_empty());
        assert_eq!(segment_names(&arena, directive), ["math"]);
    }

    #[test]
    fn lowers_multi_segment_file_import_path() {
        // A 3-segment brace-free file import lowers all segments in order with no
        // imported items — the namespace-binding shape the type checker resolves.
        let arena = lower("use lib::math::arith;");
        let directive = single_use(&arena);
        assert_eq!(directive.vis, Visibility::Private);
        assert!(directive.imported_types.is_empty());
        assert_eq!(segment_names(&arena, directive), ["lib", "math", "arith"]);
    }

    #[test]
    fn lowers_non_pub_braced_items_default_to_private() {
        // The non-`pub` counterpart of `lowers_pub_use_braced_items`: same
        // segment/imported-item split, but `vis = Private`.
        let arena = lower("use a::b::{ X, Y };");
        let directive = single_use(&arena);
        assert_eq!(directive.vis, Visibility::Private);
        assert_eq!(segment_names(&arena, directive), ["a", "b"]);
        let imported: Vec<&str> = directive
            .imported_types
            .iter()
            .map(|&t| arena.ident_name(t))
            .collect();
        assert_eq!(imported, ["X", "Y"]);
    }

    #[test]
    fn lowers_pub_deep_path_braced_items() {
        // `pub use` + a 3-segment path + a 3-item brace list: the leading `pub`
        // does not shift the positional segment/imported-item bucketing.
        let arena = lower("pub use a::b::c::{ X, Y, Z };");
        let directive = single_use(&arena);
        assert_eq!(directive.vis, Visibility::Public);
        assert!(directive.from.is_none());
        assert_eq!(segment_names(&arena, directive), ["a", "b", "c"]);
        let imported: Vec<&str> = directive
            .imported_types
            .iter()
            .map(|&t| arena.ident_name(t))
            .collect();
        assert_eq!(imported, ["X", "Y", "Z"]);
    }

    #[test]
    fn lowers_non_pub_from_defaults_to_private() {
        // The non-`pub` from-form already has happy-path coverage, but its `vis`
        // default is not asserted there; pin `Private` explicitly so a future
        // change to the visibility default is caught.
        let arena = lower("use { x } from M;");
        let directive = single_use(&arena);
        assert_eq!(directive.vis, Visibility::Private);
        assert!(directive.segments.is_empty());
        let from = directive.from.as_ref().expect("from module reference");
        let from_segments: Vec<&str> = from
            .segments
            .iter()
            .map(|&s| arena.ident_name(s))
            .collect();
        assert_eq!(from_segments, ["M"]);
    }

    #[test]
    fn use_directive_vis_default_is_private_in_ast() {
        // Direct assertion of the AST-level default: any directive built without a
        // leading `pub` carries `Visibility::Private`. Covers the bare file
        // import, the braced item import, and the from-form in one sweep so the
        // default holds uniformly across every form that lowers today.
        for src in ["use a;", "use a::b::{ X };", "use { X } from M;"] {
            let arena = lower(src);
            let directive = single_use(&arena);
            assert_eq!(
                directive.vis,
                Visibility::Private,
                "default visibility must be Private for {src:?}"
            );
        }
    }

    // -- Statements

    #[test]
    fn lowers_let_with_and_without_value() {
        let with_value = lower("fn f() { let x: i32 = 1; }");
        match single_stmt(&with_value) {
            Stmt::VarDef {
                name,
                ty,
                value,
                is_mut,
            } => {
                assert_eq!(with_value.ident_name(*name), "x");
                assert!(!is_mut);
                assert!(matches!(
                    with_value[*ty].kind,
                    TypeNode::Simple(SimpleTypeKind::I32)
                ));
                assert!(value.is_some());
            }
            other => panic!("expected var def, got {other:?}"),
        }

        let no_value = lower("fn f() { let x: i32; }");
        match single_stmt(&no_value) {
            Stmt::VarDef { value, .. } => assert!(value.is_none()),
            other => panic!("expected var def, got {other:?}"),
        }
    }

    #[test]
    fn lowers_let_mut() {
        let arena = lower("fn f() { let mut x: i32 = 1; }");
        match single_stmt(&arena) {
            Stmt::VarDef { is_mut, .. } => assert!(*is_mut),
            other => panic!("expected var def, got {other:?}"),
        }
    }

    #[test]
    fn lowers_assign() {
        let arena = lower("fn f() { x = 1; }");
        match single_stmt(&arena) {
            Stmt::Assign { left, right } => {
                assert!(matches!(arena[*left].kind, Expr::Identifier(_)));
                assert!(matches!(arena[*right].kind, Expr::NumberLiteral { .. }));
            }
            other => panic!("expected assign, got {other:?}"),
        }
    }

    #[test]
    fn lowers_return_with_expr() {
        let arena = lower("fn f() { return a; }");
        match single_stmt(&arena) {
            Stmt::Return { expr } => {
                assert!(matches!(arena[*expr].kind, Expr::Identifier(_)));
            }
            other => panic!("expected return, got {other:?}"),
        }
    }

    #[test]
    fn lowers_bare_return_as_unit_literal() {
        // `return;` with no expression must still allocate a `UnitLiteral`.
        let arena = lower("fn f() { return; }");
        match single_stmt(&arena) {
            Stmt::Return { expr } => {
                assert!(matches!(arena[*expr].kind, Expr::UnitLiteral));
            }
            other => panic!("expected return, got {other:?}"),
        }
    }

    #[test]
    fn lowers_loop_with_and_without_condition() {
        let conditional = lower("fn f() { loop c { break; } }");
        match single_stmt(&conditional) {
            Stmt::Loop { condition, body } => {
                let condition = condition.expect("loop condition");
                assert!(matches!(conditional[condition].kind, Expr::Identifier(_)));
                assert_eq!(conditional[*body].block_kind, BlockKind::Regular);
            }
            other => panic!("expected loop, got {other:?}"),
        }

        let unconditional = lower("fn f() { loop { break; } }");
        match single_stmt(&unconditional) {
            Stmt::Loop { condition, .. } => assert!(condition.is_none()),
            other => panic!("expected loop, got {other:?}"),
        }
    }

    #[test]
    fn lowers_if_else() {
        let arena = lower("fn f() { if c { x = 1; } else { y = 2; } }");
        match single_stmt(&arena) {
            Stmt::If {
                condition,
                then_block,
                else_block,
            } => {
                assert!(matches!(arena[*condition].kind, Expr::Identifier(_)));
                assert_eq!(arena[*then_block].block_kind, BlockKind::Regular);
                assert!(else_block.is_some());
            }
            other => panic!("expected if, got {other:?}"),
        }
    }

    #[test]
    fn lowers_if_else_if() {
        // The grammar flattens the whole chain into one if-statement node;
        // lowering desugars it into nested `Stmt::If`s. Each `else if` becomes the
        // enclosing arm's `else_block` (a synthetic regular block wrapping the
        // nested `if`), matching the shape of an explicit `else { if … }`.
        let arena =
            lower("fn f() { if a { return 1; } else if b { return 2; } else { return 3; } }");
        // Outer arm: `if a { return 1; } else <nested>`.
        let (b_cond, b_else) = match single_stmt(&arena) {
            Stmt::If {
                condition,
                then_block,
                else_block,
            } => {
                match &arena[*condition].kind {
                    Expr::Identifier(id) => assert_eq!(arena.ident_name(*id), "a"),
                    other => panic!("expected identifier condition, got {other:?}"),
                }
                let then_stmts = &arena[*then_block].stmts;
                assert_eq!(then_stmts.len(), 1);
                assert!(matches!(arena[then_stmts[0]].kind, Stmt::Return { .. }));

                let else_block = else_block.expect("else-if arm");
                let else_stmts = &arena[else_block].stmts;
                assert_eq!(else_stmts.len(), 1);
                match &arena[else_stmts[0]].kind {
                    Stmt::If {
                        condition,
                        else_block,
                        ..
                    } => (*condition, *else_block),
                    other => panic!("expected nested if, got {other:?}"),
                }
            }
            other => panic!("expected if, got {other:?}"),
        };
        // Nested arm: `if b { return 2; } else { return 3; }`.
        match &arena[b_cond].kind {
            Expr::Identifier(id) => assert_eq!(arena.ident_name(*id), "b"),
            other => panic!("expected identifier condition, got {other:?}"),
        }
        let final_else = b_else.expect("trailing else arm");
        let final_stmts = &arena[final_else].stmts;
        assert_eq!(final_stmts.len(), 1);
        assert!(matches!(arena[final_stmts[0]].kind, Stmt::Return { .. }));
    }

    #[test]
    fn lowers_if_else_if_no_final_else() {
        // An `if` / `else if` with no trailing bare `else`: the outer arm's
        // `else_block` still wraps the nested `if`, whose own `else_block` is
        // `None`.
        let arena = lower("fn f() { if a { return 1; } else if b { return 2; } }");
        let nested_else = match single_stmt(&arena) {
            Stmt::If { else_block, .. } => {
                let else_block = else_block.expect("else-if arm");
                let else_stmts = &arena[else_block].stmts;
                assert_eq!(else_stmts.len(), 1);
                match &arena[else_stmts[0]].kind {
                    Stmt::If {
                        condition,
                        else_block,
                        ..
                    } => {
                        match &arena[*condition].kind {
                            Expr::Identifier(id) => assert_eq!(arena.ident_name(*id), "b"),
                            other => panic!("expected identifier condition, got {other:?}"),
                        }
                        *else_block
                    }
                    other => panic!("expected nested if, got {other:?}"),
                }
            }
            other => panic!("expected if, got {other:?}"),
        };
        assert!(nested_else.is_none(), "no trailing else expected");
    }

    #[test]
    fn lowers_multi_else_if_chain() {
        // A three-condition chain nests three deep: `a` → `b` → `c` → bare else.
        // Walk every level, asserting the condition identity at each.
        let arena = lower(
            "fn f() { if a { return 1; } else if b { return 2; } \
             else if c { return 3; } else { return 4; } }",
        );

        // Level a.
        let a_else = match single_stmt(&arena) {
            Stmt::If {
                condition,
                else_block,
                ..
            } => {
                assert_cond_ident(&arena, *condition, "a");
                else_block.expect("else after arm a")
            }
            other => panic!("expected if, got {other:?}"),
        };

        // Level b.
        let b_else = match nested_if(&arena, a_else) {
            Stmt::If {
                condition,
                else_block,
                ..
            } => {
                assert_cond_ident(&arena, *condition, "b");
                else_block.expect("else after arm b")
            }
            other => panic!("expected nested if b, got {other:?}"),
        };

        // Level c, then the bare final else.
        let c_else = match nested_if(&arena, b_else) {
            Stmt::If {
                condition,
                else_block,
                ..
            } => {
                assert_cond_ident(&arena, *condition, "c");
                else_block.expect("bare else after arm c")
            }
            other => panic!("expected nested if c, got {other:?}"),
        };
        let final_stmts = &arena[c_else].stmts;
        assert_eq!(final_stmts.len(), 1);
        assert!(matches!(arena[final_stmts[0]].kind, Stmt::Return { .. }));
    }

    #[test]
    fn lowers_plain_if_has_no_else() {
        let arena = lower("fn f() { if c { x = 1; } }");
        match single_stmt(&arena) {
            Stmt::If { else_block, .. } => assert!(else_block.is_none()),
            other => panic!("expected if, got {other:?}"),
        }
    }

    #[test]
    fn conditionless_if_lowers_its_block_once() {
        // Pins error-recovery for a conditionless `if`: the parser attaches a
        // single block and no condition, so lowering must consume that block
        // exactly once, as the synthetic arm's `then_block`. A seed that also
        // lowered a trailing block into an `else_block` when there is no arm to
        // pair it against would lower the same source block twice, giving it two
        // `BlockId`s whose statements downstream per-statement passes would then
        // visit twice. Uses `parse` directly since the input is malformed.
        let result = parse("fn f() { if else { return 2; } }");
        assert!(
            !result.errors.is_empty(),
            "a conditionless if must report a parse error"
        );
        match single_stmt(&result.arena) {
            Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                let then_stmts = &result.arena[*then_block].stmts;
                assert_eq!(then_stmts.len(), 1, "the single block is the then-arm");
                assert!(matches!(
                    result.arena[then_stmts[0]].kind,
                    Stmt::Return { .. }
                ));
                assert!(
                    else_block.is_none(),
                    "the block must not be lowered a second time as an else"
                );
            }
            other => panic!("expected if, got {other:?}"),
        }
    }

    #[test]
    fn lowers_assert() {
        let arena = lower("fn f() { assert x; }");
        match single_stmt(&arena) {
            Stmt::Assert { expr } => {
                assert!(matches!(arena[*expr].kind, Expr::Identifier(_)));
            }
            other => panic!("expected assert, got {other:?}"),
        }
    }

    #[test]
    fn lowers_break() {
        let arena = lower("fn f() { break; }");
        assert!(matches!(single_stmt(&arena), Stmt::Break));
    }

    #[test]
    fn lowers_const_in_body() {
        let arena = lower("fn f() { const C: i32 = 1; }");
        match single_stmt(&arena) {
            Stmt::ConstDef(def_id) => {
                assert!(matches!(arena[*def_id].kind, Def::Constant { .. }));
            }
            other => panic!("expected const def stmt, got {other:?}"),
        }
    }

    #[test]
    fn drops_rejected_type_in_body() {
        // Statement position takes the same refused production and drops it the
        // same way: the alias contributes no statement, and the statement after
        // it still lowers, so the drop skips exactly one child.
        let arena = lower_rejected(
            "fn f() { type T = i32; let x: i32 = 1; }",
            &[TYPE_ALIAS_MESSAGE],
        );
        match single_stmt(&arena) {
            Stmt::VarDef { name, .. } => assert_eq!(arena.ident_name(*name), "x"),
            other => panic!("expected the let statement, got {other:?}"),
        }
    }

    #[test]
    fn lowers_nondet_blocks() {
        // Each non-det block (`forall`/`exists`/`unique`/`assume`) lowers to a
        // block statement carrying the matching `BlockKind`.
        let forall = lower("fn f() { forall { return (); } }");
        assert_eq!(nondet_block_kind(&forall), BlockKind::Forall);

        let exists = lower("fn f() { exists { return (); } }");
        assert_eq!(nondet_block_kind(&exists), BlockKind::Exists);

        let unique = lower("fn f() { unique { return (); } }");
        assert_eq!(nondet_block_kind(&unique), BlockKind::Unique);

        let assume = lower("fn f() { assume { return (); } }");
        assert_eq!(nondet_block_kind(&assume), BlockKind::Assume);
    }

    /// The `BlockKind` of the single block statement in the function body.
    fn nondet_block_kind(arena: &AstArena) -> BlockKind {
        match single_stmt(arena) {
            Stmt::Block(block_id) => arena[*block_id].block_kind,
            other => panic!("expected block statement, got {other:?}"),
        }
    }

    // -- Expressions

    #[test]
    fn lowers_binary_operators() {
        let add = lower("fn f() { a + b; }");
        match single_expr(&add) {
            Expr::Binary { op, .. } => assert_eq!(*op, OperatorKind::Add),
            other => panic!("expected binary, got {other:?}"),
        }

        let mul = lower("fn f() { a * b; }");
        match single_expr(&mul) {
            Expr::Binary { op, .. } => assert_eq!(*op, OperatorKind::Mul),
            other => panic!("expected binary, got {other:?}"),
        }

        let eq = lower("fn f() { a == b; }");
        match single_expr(&eq) {
            Expr::Binary { op, .. } => assert_eq!(*op, OperatorKind::Eq),
            other => panic!("expected binary, got {other:?}"),
        }
    }

    #[test]
    fn lowers_prefix_unary_operators() {
        let not = lower("fn f() { !flag; }");
        match single_expr(&not) {
            Expr::PrefixUnary { op, .. } => assert_eq!(*op, UnaryOperatorKind::Not),
            other => panic!("expected prefix unary, got {other:?}"),
        }

        let neg = lower("fn f() { -x; }");
        match single_expr(&neg) {
            Expr::PrefixUnary { op, .. } => assert_eq!(*op, UnaryOperatorKind::Neg),
            other => panic!("expected prefix unary, got {other:?}"),
        }

        let bitnot = lower("fn f() { ~bits; }");
        match single_expr(&bitnot) {
            Expr::PrefixUnary { op, .. } => assert_eq!(*op, UnaryOperatorKind::BitNot),
            other => panic!("expected prefix unary, got {other:?}"),
        }
    }

    /// The operand and target of the single conversion statement in `src`.
    fn single_cast(arena: &AstArena) -> (ExprId, TypeId) {
        match single_expr(arena) {
            Expr::Cast { expr, ty } => (*expr, *ty),
            other => panic!("expected a conversion, got {other:?}"),
        }
    }

    #[test]
    fn lowers_cast_to_each_primitive_target() {
        for (src, expected) in [
            ("fn f() { x as i8; }", SimpleTypeKind::I8),
            ("fn f() { x as i16; }", SimpleTypeKind::I16),
            ("fn f() { x as i32; }", SimpleTypeKind::I32),
            ("fn f() { x as i64; }", SimpleTypeKind::I64),
            ("fn f() { x as i128; }", SimpleTypeKind::I128),
            ("fn f() { x as u8; }", SimpleTypeKind::U8),
            ("fn f() { x as u16; }", SimpleTypeKind::U16),
            ("fn f() { x as u32; }", SimpleTypeKind::U32),
            ("fn f() { x as u64; }", SimpleTypeKind::U64),
            ("fn f() { x as u128; }", SimpleTypeKind::U128),
            ("fn f() { x as bool; }", SimpleTypeKind::Bool),
            ("fn f() { x as (); }", SimpleTypeKind::Unit),
        ] {
            let arena = lower(src);
            let (operand, ty) = single_cast(&arena);
            assert_cond_ident(&arena, operand, "x");
            assert_eq!(
                type_kind(&arena, ty),
                &TypeNode::Simple(expected),
                "wrong target for {src:?}"
            );
        }
    }

    #[test]
    fn lowers_cast_to_named_and_array_targets() {
        let arena = lower("fn f() { x as Foo; }");
        let (_, ty) = single_cast(&arena);
        match type_kind(&arena, ty) {
            TypeNode::Custom(name) => assert_eq!(arena.ident_name(*name), "Foo"),
            other => panic!("expected a custom target, got {other:?}"),
        }

        let arena = lower("fn f() { x as m::Foo; }");
        let (_, ty) = single_cast(&arena);
        match type_kind(&arena, ty) {
            TypeNode::Qualified { qualifier, name } => {
                let qualifier: Vec<&str> =
                    qualifier.iter().map(|id| arena.ident_name(*id)).collect();
                assert_eq!(qualifier, ["m"]);
                assert_eq!(arena.ident_name(*name), "Foo");
            }
            other => panic!("expected a qualified target, got {other:?}"),
        }

        let arena = lower("fn f() { x as [u8; 4]; }");
        let (_, ty) = single_cast(&arena);
        match type_kind(&arena, ty) {
            TypeNode::Array { element, size } => {
                assert_eq!(
                    type_kind(&arena, *element),
                    &TypeNode::Simple(SimpleTypeKind::U8)
                );
                assert!(
                    matches!(&arena[*size].kind, Expr::NumberLiteral { value } if value == "4")
                );
            }
            other => panic!("expected an array target, got {other:?}"),
        }
    }

    /// The operand keeps its own kind: the conversion wraps a prefix operator,
    /// a call, a postfix chain or a parenthesized sum, and the conversion's
    /// location spans operand through target.
    #[test]
    fn lowers_cast_operand_of_each_kind() {
        let src = "fn f() { -x as i64; }";
        let arena = lower(src);
        let (operand, _) = single_cast(&arena);
        assert!(matches!(
            arena[operand].kind,
            Expr::PrefixUnary {
                op: UnaryOperatorKind::Neg,
                ..
            }
        ));

        let arena = lower("fn f() { g(y) as u64; }");
        let (operand, _) = single_cast(&arena);
        assert!(matches!(arena[operand].kind, Expr::FunctionCall { .. }));

        let arena = lower("fn f() { s.a[0] as u64; }");
        let (operand, _) = single_cast(&arena);
        assert!(matches!(arena[operand].kind, Expr::ArrayIndexAccess { .. }));

        let arena = lower("fn f() { (a + b) as u64; }");
        let (operand, _) = single_cast(&arena);
        match &arena[operand].kind {
            Expr::Parenthesized { expr } => assert!(matches!(
                arena[*expr].kind,
                Expr::Binary {
                    op: OperatorKind::Add,
                    ..
                }
            )),
            other => panic!("expected a parenthesized operand, got {other:?}"),
        }

        let arena = lower("fn f() { 5 as u64; }");
        let (operand, _) = single_cast(&arena);
        assert!(matches!(&arena[operand].kind, Expr::NumberLiteral { value } if value == "5"));

        let src = "fn f() { abc as u16; }";
        let arena = lower(src);
        let Stmt::Expr(cast) = single_stmt(&arena) else {
            panic!("expected an expression statement");
        };
        let location = arena[*cast].location;
        assert_eq!(
            &src[location.offset_start as usize..location.offset_end as usize],
            "abc as u16"
        );
    }

    #[test]
    fn lowers_chained_casts_inside_out() {
        let arena = lower("fn f() { x as u8 as u16 as u32; }");
        let (middle, outer_ty) = single_cast(&arena);
        assert_eq!(
            type_kind(&arena, outer_ty),
            &TypeNode::Simple(SimpleTypeKind::U32)
        );
        let Expr::Cast {
            expr: inner,
            ty: middle_ty,
        } = &arena[middle].kind
        else {
            panic!("expected a conversion, got {:?}", arena[middle].kind);
        };
        assert_eq!(
            type_kind(&arena, *middle_ty),
            &TypeNode::Simple(SimpleTypeKind::U16)
        );
        let Expr::Cast {
            expr: x,
            ty: inner_ty,
        } = &arena[*inner].kind
        else {
            panic!("expected a conversion, got {:?}", arena[*inner].kind);
        };
        assert_eq!(
            type_kind(&arena, *inner_ty),
            &TypeNode::Simple(SimpleTypeKind::U8)
        );
        assert_cond_ident(&arena, *x, "x");
    }

    /// Under a binary operator the conversion is the operand it binds to, not
    /// the operator's whole expression.
    #[test]
    fn lowers_cast_under_a_binary_operator() {
        let arena = lower("fn f() { a * b as u64; }");
        let Expr::Binary { left, right, op } = single_expr(&arena) else {
            panic!("expected a binary expression");
        };
        assert_eq!(*op, OperatorKind::Mul);
        assert_cond_ident(&arena, *left, "a");
        let Expr::Cast { expr, .. } = &arena[*right].kind else {
            panic!("expected the right operand to be the conversion");
        };
        assert_cond_ident(&arena, *expr, "b");

        for src in [
            "fn f() { x as i64 -1; }",
            "fn f() { x as i128 -1; }",
            "fn f() { x as u128-1; }",
        ] {
            let arena = lower(src);
            let Expr::Binary { left, right, op } = single_expr(&arena) else {
                panic!("expected a subtraction for {src:?}");
            };
            assert_eq!(*op, OperatorKind::Sub, "{src:?}");
            assert!(matches!(arena[*left].kind, Expr::Cast { .. }), "{src:?}");
            assert!(
                matches!(&arena[*right].kind, Expr::NumberLiteral { value } if value == "1"),
                "{src:?}"
            );
        }
    }

    #[test]
    fn lowers_cast_as_a_condition_root() {
        let arena = lower("fn f() { if x as bool { } }");
        let Stmt::If { condition, .. } = single_stmt(&arena) else {
            panic!("expected an if statement");
        };
        assert!(matches!(arena[*condition].kind, Expr::Cast { .. }));

        let arena = lower("fn f() { loop x as bool { break; } }");
        let Stmt::Loop {
            condition: Some(condition),
            ..
        } = single_stmt(&arena)
        else {
            panic!("expected a conditional loop");
        };
        assert!(matches!(arena[*condition].kind, Expr::Cast { .. }));
    }

    /// A target the grammar could not parse has been reported once; lowering
    /// adds no second diagnostic and stands the unit type in for it.
    #[test]
    fn lowers_cast_with_missing_target_to_the_unit_type() {
        let arena = lower_rejected("fn f() { x as; }", &["expected a type"]);
        let (operand, ty) = single_cast(&arena);
        assert_cond_ident(&arena, operand, "x");
        assert_eq!(
            type_kind(&arena, ty),
            &TypeNode::Simple(SimpleTypeKind::Unit)
        );
    }

    #[test]
    fn lowers_checked_and_wrapping_annotations() {
        for (src, expected) in [
            ("fn f() { checked(1 + 2); }", ArithMode::Checked),
            ("fn f() { wrapping(1 + 2); }", ArithMode::Wrapping),
        ] {
            let arena = lower(src);
            match single_expr(&arena) {
                Expr::ArithMode { mode, expr } => {
                    assert_eq!(*mode, expected, "wrong mode for {src:?}");
                    assert!(
                        matches!(arena[*expr].kind, Expr::Binary { .. }),
                        "the annotated expression must be the addition for {src:?}"
                    );
                }
                other => panic!("expected an arithmetic-mode annotation, got {other:?}"),
            }
        }
    }

    #[test]
    fn arith_mode_annotations_nest_innermost_last() {
        // The annotation is an atom, so `wrapping(b + c)` is one operand of the
        // multiplication rather than something the outer `checked` ends at.
        let arena = lower("fn f() { checked(a * wrapping(b + c)); }");
        let Expr::ArithMode {
            mode: outer,
            expr: product,
        } = single_expr(&arena)
        else {
            panic!("expected an arithmetic-mode annotation");
        };
        assert_eq!(*outer, ArithMode::Checked);
        let Expr::Binary {
            right,
            op: OperatorKind::Mul,
            ..
        } = &arena[*product].kind
        else {
            panic!("expected the annotated expression to be a multiplication");
        };
        let Expr::ArithMode {
            mode: inner_mode,
            expr: sum,
        } = &arena[*right].kind
        else {
            panic!("expected the right operand to be the inner annotation");
        };
        assert_eq!(*inner_mode, ArithMode::Wrapping);
        assert!(matches!(
            arena[*sum].kind,
            Expr::Binary {
                op: OperatorKind::Add,
                ..
            }
        ));
    }

    #[test]
    fn arith_mode_annotation_governs_only_its_own_parentheses() {
        // `checked(a) * b` is a multiplication of an annotated operand, not an
        // annotation over the whole product: the keyword form is a primary
        // expression, so the annotation closes at its `)`.
        let arena = lower("fn f() { checked(a) * b; }");
        let Expr::Binary {
            left,
            op: OperatorKind::Mul,
            ..
        } = single_expr(&arena)
        else {
            panic!("expected a multiplication at the top");
        };
        assert!(matches!(arena[*left].kind, Expr::ArithMode { .. }));
    }

    /// The 128-bit type names are keywords like every other type name, so a
    /// declaration or reference spelled with one is refused wherever a name
    /// is read (#559).
    #[test]
    fn the_128_bit_type_names_are_reserved_words() {
        for name in ["u128", "i128"] {
            for src in [
                format!("fn {name}() {{ }}"),
                format!("fn f() {{ let {name}: i32 = 1; }}"),
                format!("fn f({name}: i32) {{ }}"),
                format!("struct S {{ {name}: i32; }}"),
                format!("fn f(s: S) -> i32 {{ return s.{name}; }}"),
                format!("enum E {{ {name}, Other }}"),
                format!("struct {name} {{ x: i32; }}"),
                format!("const {name}: i32 = 1;"),
                format!("use {name}::helper;"),
            ] {
                let result = parse(&src);
                assert!(
                    !result.errors.is_empty(),
                    "{src:?} must be rejected now that `{name}` is a keyword"
                );
            }
        }
    }

    #[test]
    fn checked_and_wrapping_are_reserved_words() {
        // Reserving them is what keeps `checked(x)` from ever meaning a call:
        // a declaration spelled either way is refused where the name is written.
        //
        // The break reaches every position the lexer's identifier rule feeds,
        // not only the two declaration forms: a struct field, the name after a
        // `.`, an enum variant and a `use` path segment all read their name
        // from the same token, so each is listed here rather than left to be
        // discovered by whoever writes one.
        for src in [
            "fn checked() { }",
            "fn wrapping() { }",
            "fn f() { let checked: i32 = 1; }",
            "fn f() { let wrapping: i32 = 1; }",
            "struct S { checked: i32; }",
            "struct S { wrapping: i32; }",
            "fn f(s: S) -> i32 { return s.wrapping; }",
            "fn f(s: S) -> i32 { return s.checked; }",
            "enum E { checked, Other }",
            "enum E { Other, wrapping }",
            "use wrapping::helper;",
            "use lib::checked::helper;",
        ] {
            let result = parse(src);
            assert!(
                !result.errors.is_empty(),
                "{src:?} must be rejected now that both spellings are keywords"
            );
        }
    }

    #[test]
    fn arith_mode_annotation_without_parentheses_reports_the_missing_one() {
        // One diagnostic per mistake: the operand is still taken, so nothing
        // downstream re-reports the same keystroke.
        let arena = lower_rejected(
            "fn f() { checked 1 + 2; }",
            &["`checked` takes the expression it governs in parentheses: write `checked(a + b)`"],
        );
        let Expr::ArithMode { expr, .. } = single_expr(&arena) else {
            panic!("expected an arithmetic-mode annotation");
        };
        assert!(matches!(arena[*expr].kind, Expr::Binary { .. }));
        lower_rejected("fn f() { wrapping(1 + 2; }", &["expected RParen"]);
        lower_rejected(
            "fn f() { wrapping(); }",
            &["`wrapping(...)` needs an expression to govern"],
        );
    }

    #[test]
    fn arith_mode_annotation_with_no_operand_lowers_to_an_error_expression() {
        // The keyword alone leaves the node without an operand; lowering must
        // still produce an expression so the statement has something to hold.
        let arena = lower_rejected(
            "fn f() { checked; }",
            &["`checked` takes the expression it governs in parentheses: write `checked(a + b)`"],
        );
        let Expr::ArithMode { expr, .. } = single_expr(&arena) else {
            panic!("expected an arithmetic-mode annotation");
        };
        assert!(matches!(
            &arena[*expr].kind,
            Expr::Identifier(id) if arena[*id].name == "<error>"
        ));
    }

    #[test]
    fn lowers_parenthesized() {
        let arena = lower("fn f() { (1 + 2); }");
        match single_expr(&arena) {
            Expr::Parenthesized { expr } => {
                assert!(matches!(arena[*expr].kind, Expr::Binary { .. }));
            }
            other => panic!("expected parenthesized, got {other:?}"),
        }
    }

    #[test]
    fn lowers_function_call_with_named_and_positional_args() {
        let arena = lower("fn f() { g(x: 1, 2); }");
        match single_expr(&arena) {
            Expr::FunctionCall { function, args, .. } => {
                assert!(matches!(arena[*function].kind, Expr::Identifier(_)));
                assert_eq!(args.len(), 2);
                let (first_name, _) = &args[0];
                let first_name = first_name.expect("named first argument");
                assert_eq!(arena.ident_name(first_name), "x");
                let (second_name, _) = &args[1];
                assert!(second_name.is_none());
            }
            other => panic!("expected function call, got {other:?}"),
        }
    }

    #[test]
    fn lowers_array_index() {
        let arena = lower("fn f() { arr[0]; }");
        match single_expr(&arena) {
            Expr::ArrayIndexAccess { array, index } => {
                assert!(matches!(arena[*array].kind, Expr::Identifier(_)));
                assert!(matches!(arena[*index].kind, Expr::NumberLiteral { .. }));
            }
            other => panic!("expected array index, got {other:?}"),
        }
    }

    #[test]
    fn lowers_member_access() {
        let arena = lower("fn f() { s.field; }");
        match single_expr(&arena) {
            Expr::MemberAccess { expr, name } => {
                assert!(matches!(arena[*expr].kind, Expr::Identifier(_)));
                assert_eq!(arena.ident_name(*name), "field");
            }
            other => panic!("expected member access, got {other:?}"),
        }
    }

    #[test]
    fn lowers_qualified_name_expression() {
        // `a::b` in expression position lowers to `TypeMemberAccess`, mirroring
        // the legacy builder.
        let arena = lower("fn f() { a::b; }");
        match single_expr(&arena) {
            Expr::TypeMemberAccess { expr, name } => {
                assert!(matches!(arena[*expr].kind, Expr::Identifier(_)));
                assert_eq!(arena.ident_name(*name), "b");
            }
            other => panic!("expected type-member access, got {other:?}"),
        }
    }

    #[test]
    fn lowers_struct_literal() {
        let arena = lower("fn f() { S { a: 1 }; }");
        match single_expr(&arena) {
            Expr::StructLiteral { name, fields } => {
                assert_eq!(arena.ident_name(*name), "S");
                assert_eq!(fields.len(), 1);
                let (field_name, field_value) = &fields[0];
                assert_eq!(arena.ident_name(*field_name), "a");
                assert!(matches!(
                    arena[*field_value].kind,
                    Expr::NumberLiteral { .. }
                ));
            }
            other => panic!("expected struct literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_single_segment_qualified_struct_literal() {
        // `geo::Point { .. }` lowers to a struct literal whose name carries the
        // whole `::`-qualified head, which the type checker splits.
        let arena = lower("fn f() { geo::Point { x: 1 }; }");
        match single_expr(&arena) {
            Expr::StructLiteral { name, fields } => {
                assert_eq!(arena.ident_name(*name), "geo::Point");
                assert_eq!(fields.len(), 1);
            }
            other => panic!("expected struct literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_multi_segment_qualified_struct_literal() {
        // The previously-failing case (#63): a deeper `::` chain before `{` must
        // produce the same single-qualified-head struct literal as the
        // single-segment form, so the type checker's `rsplit_once("::")` sees the
        // whole path.
        let arena = lower("fn f() { lib::geo::Point { x: 1, y: 2 }; }");
        match single_expr(&arena) {
            Expr::StructLiteral { name, fields } => {
                assert_eq!(arena.ident_name(*name), "lib::geo::Point");
                assert_eq!(fields.len(), 2);
                assert_eq!(arena.ident_name(fields[0].0), "x");
                assert_eq!(arena.ident_name(fields[1].0), "y");
            }
            other => panic!("expected struct literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_deep_qualified_struct_literal_empty_body() {
        let arena = lower("fn f() { a::b::c::Point { }; }");
        match single_expr(&arena) {
            Expr::StructLiteral { name, fields } => {
                assert_eq!(arena.ident_name(*name), "a::b::c::Point");
                assert!(fields.is_empty());
            }
            other => panic!("expected struct literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_identifier() {
        let arena = lower("fn f() { x; }");
        match single_expr(&arena) {
            Expr::Identifier(id) => assert_eq!(arena.ident_name(*id), "x"),
            other => panic!("expected identifier, got {other:?}"),
        }
    }

    #[test]
    fn lowers_number_literal_keeps_raw_text() {
        let arena = lower("fn f() { 42; }");
        match single_expr(&arena) {
            Expr::NumberLiteral { value } => assert_eq!(value, "42"),
            other => panic!("expected number literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_negative_number_literal_keeps_leading_minus() {
        // `-42` is lexed as a single number literal, not a unary minus, so the
        // stored raw text includes the leading `-`.
        let arena = lower("fn f() { -42; }");
        match single_expr(&arena) {
            Expr::NumberLiteral { value } => assert_eq!(value, "-42"),
            other => panic!("expected number literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_glued_infix_subtraction_as_binary() {
        // `v-1` reaches lowering as three tokens, so the minus becomes the
        // operator and the right operand keeps the bare digits.
        let arena = lower("fn f() { v-1; }");
        match single_expr(&arena) {
            Expr::Binary { op, right, .. } => {
                assert_eq!(*op, OperatorKind::Sub);
                match &arena[*right].kind {
                    Expr::NumberLiteral { value } => assert_eq!(value, "1"),
                    other => panic!("expected a number literal operand, got {other:?}"),
                }
            }
            other => panic!("expected binary, got {other:?}"),
        }
    }

    /// A malformed literal's node spans the tail the grammar consumed alongside
    /// the digits (`16i64`), so the value must come from the `Number` token, not
    /// the node. A poisoned `"16i64"` fails every downstream `parse` of it: the
    /// range check reports a spurious "out of range", and codegen and the spec
    /// translator hit their unparseable-literal invariants on any path that runs
    /// past a recovered parse.
    #[test]
    fn lowers_malformed_number_literals_to_digits_only() {
        for (src, expected) in [
            ("fn f() { 16i64; }", "16"),
            ("fn f() { 16_i64; }", "16"),
            ("fn f() { 5i128; }", "5"),
            ("fn f() { 1_000; }", "1"),
            ("fn f() { 0x1F; }", "0"),
            ("fn f() { 0b01; }", "0"),
            ("fn f() { 5usize; }", "5"),
            (
                "fn f() { -9223372036854775808i64; }",
                "-9223372036854775808",
            ),
        ] {
            let arena = parse(src).arena;
            match single_expr(&arena) {
                Expr::NumberLiteral { value } => assert_eq!(value, expected, "for {src:?}"),
                other => panic!("expected number literal for {src:?}, got {other:?}"),
            }
        }
    }

    /// Spec bodies lower through the same expression path, and are where a
    /// poisoned value would do the most damage: the spec translator turns
    /// literals into constants inside proof obligations, so a wrong constant
    /// makes the proof about a different program than the one that runs. The
    /// `forall`/`assume` shape is where such a literal actually appears.
    #[test]
    fn lowers_malformed_literals_in_a_spec_body_to_digits_only() {
        for (src, expected) in [
            (
                "spec S { fn p(a: i64) -> bool { return a > 1_000; } }",
                vec!["1"],
            ),
            (
                "spec S { fn p() forall { let n: i64 = @; \
                 assume { assert(n > 16i64); } assert(n > 0); } }",
                vec!["16", "0"],
            ),
        ] {
            let arena = parse(src).arena;
            let literals: Vec<&str> = arena
                .exprs
                .iter()
                .filter_map(|(_, expr)| match &expr.kind {
                    Expr::NumberLiteral { value } => Some(value.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(literals, expected, "for {src:?}");
        }
    }

    /// An array *size* is a `number_literal` too, so the same truncation applies
    /// — here it silently shortens a type rather than a value.
    #[test]
    fn lowers_malformed_array_size_to_digits_only() {
        let arena = parse("fn f() { let x: [i32; 1_0] = a; }").arena;
        let literals: Vec<&str> = arena
            .exprs
            .iter()
            .filter_map(|(_, expr)| match &expr.kind {
                Expr::NumberLiteral { value } => Some(value.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(literals, vec!["1"]);
    }

    #[test]
    fn lowers_bool_literals() {
        let t = lower("fn f() { true; }");
        match single_expr(&t) {
            Expr::BoolLiteral { value } => assert!(*value),
            other => panic!("expected bool literal, got {other:?}"),
        }

        let f = lower("fn f() { false; }");
        match single_expr(&f) {
            Expr::BoolLiteral { value } => assert!(!value),
            other => panic!("expected bool literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_string_literal_keeps_quotes() {
        let arena = lower("fn f() { \"hello\"; }");
        match single_expr(&arena) {
            Expr::StringLiteral { value } => assert_eq!(value, "\"hello\""),
            other => panic!("expected string literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_array_literal() {
        let arena = lower("fn f() { [1, 2, 3]; }");
        match single_expr(&arena) {
            Expr::ArrayLiteral { elements } => assert_eq!(elements.len(), 3),
            other => panic!("expected array literal, got {other:?}"),
        }
    }

    #[test]
    fn lowers_array_repeat() {
        let arena = lower("fn f() { [7; 3]; }");
        match single_expr(&arena) {
            Expr::ArrayRepeat { value, count } => {
                assert!(
                    matches!(&arena[*value].kind, Expr::NumberLiteral { value } if value == "7")
                );
                assert!(
                    matches!(&arena[*count].kind, Expr::NumberLiteral { value } if value == "3")
                );
            }
            other => panic!("expected array repeat, got {other:?}"),
        }
    }

    /// A truncated repeat still lowers to one, with an error expression for the
    /// missing count, so later phases see the shape the user was writing.
    #[test]
    fn lowers_a_repeat_with_a_missing_count() {
        let result = parse("fn f() { [7; ]; }");
        assert!(!result.errors.is_empty(), "the missing count is reported");
        let found = result
            .arena
            .exprs
            .iter()
            .any(|(_, data)| matches!(data.kind, Expr::ArrayRepeat { .. }));
        assert!(found, "the repeat survives recovery");
    }

    #[test]
    fn lowers_unit_literal() {
        let arena = lower("fn f() { (); }");
        assert!(matches!(single_expr(&arena), Expr::UnitLiteral));
    }

    #[test]
    fn lowers_uzumaki() {
        let arena = lower("fn f() { @; }");
        assert!(matches!(single_expr(&arena), Expr::Uzumaki));
    }

    #[test]
    fn lowers_generic_name_expression() {
        // A generic name in expression position lowers to `Expr::Type` wrapping
        // a `TypeNode::Generic`.
        let arena = lower("fn f() { Vec i32'; }");
        match single_expr(&arena) {
            Expr::Type(type_id) => match &arena[*type_id].kind {
                TypeNode::Generic { base, params } => {
                    assert_eq!(arena.ident_name(*base), "Vec");
                    assert_eq!(params.len(), 1);
                    assert_eq!(arena.ident_name(params[0]), "i32");
                }
                other => panic!("expected generic type, got {other:?}"),
            },
            other => panic!("expected type expression, got {other:?}"),
        }
    }

    // -- Types

    /// The annotated type `kind` of `fn f() { let v: <ty> = x; }`.
    fn let_type(arena: &AstArena) -> &TypeNode {
        match single_stmt(arena) {
            Stmt::VarDef { ty, .. } => &arena[*ty].kind,
            other => panic!("expected var def, got {other:?}"),
        }
    }

    #[test]
    fn lowers_primitive_types() {
        let cases = [
            ("fn f() { let v: i8 = x; }", SimpleTypeKind::I8),
            ("fn f() { let v: i16 = x; }", SimpleTypeKind::I16),
            ("fn f() { let v: i32 = x; }", SimpleTypeKind::I32),
            ("fn f() { let v: i64 = x; }", SimpleTypeKind::I64),
            ("fn f() { let v: i128 = x; }", SimpleTypeKind::I128),
            ("fn f() { let v: u8 = x; }", SimpleTypeKind::U8),
            ("fn f() { let v: u16 = x; }", SimpleTypeKind::U16),
            ("fn f() { let v: u32 = x; }", SimpleTypeKind::U32),
            ("fn f() { let v: u64 = x; }", SimpleTypeKind::U64),
            ("fn f() { let v: u128 = x; }", SimpleTypeKind::U128),
            ("fn f() { let v: bool = x; }", SimpleTypeKind::Bool),
        ];
        for (src, expected) in cases {
            let arena = lower(src);
            match let_type(&arena) {
                TypeNode::Simple(kind) => {
                    assert_eq!(*kind, expected, "type mismatch for {src:?}");
                }
                other => panic!("expected simple type for {src:?}, got {other:?}"),
            }
        }
    }

    #[test]
    fn lowers_unit_type() {
        // The unit type is spelled `()` and lowers to `SimpleTypeKind::Unit`.
        let arena = lower("fn f() -> () { return; }");
        match single_def(&arena) {
            Def::Function { returns, .. } => {
                let returns = returns.expect("declared return type");
                assert!(matches!(
                    arena[returns].kind,
                    TypeNode::Simple(SimpleTypeKind::Unit)
                ));
            }
            other => panic!("expected function, got {other:?}"),
        }
    }

    #[test]
    fn lowers_array_type() {
        let arena = lower("fn f() { let v: [i32; 3] = x; }");
        match let_type(&arena) {
            TypeNode::Array { element, size } => {
                assert!(matches!(
                    arena[*element].kind,
                    TypeNode::Simple(SimpleTypeKind::I32)
                ));
                assert!(matches!(arena[*size].kind, Expr::NumberLiteral { .. }));
            }
            other => panic!("expected array type, got {other:?}"),
        }
    }

    /// The parameter types of a function type, and whether it has a return type.
    fn fn_type_shape(src: &str) -> (Vec<TypeNode>, bool) {
        let arena = lower(src);
        match let_type(&arena) {
            TypeNode::Function { params, ret } => (
                params.iter().map(|p| arena[*p].kind.clone()).collect(),
                ret.is_some(),
            ),
            other => panic!("expected function type, got {other:?}"),
        }
    }

    #[test]
    fn lowers_fn_type() {
        let arena = lower("fn f() { let v: fn(i32) -> i32 = h; }");
        match let_type(&arena) {
            TypeNode::Function { params, ret } => {
                assert_eq!(params.len(), 1);
                assert!(matches!(
                    arena[params[0]].kind,
                    TypeNode::Simple(SimpleTypeKind::I32)
                ));
                let ret = ret.expect("declared return type");
                assert!(matches!(
                    arena[ret].kind,
                    TypeNode::Simple(SimpleTypeKind::I32)
                ));
            }
            other => panic!("expected function type, got {other:?}"),
        }
    }

    /// Every parameter of a function type is kept, in order (#392).
    #[test]
    fn a_fn_type_keeps_every_parameter_type() {
        let (params, has_ret) = fn_type_shape("fn f() { let v: fn(i32, bool) -> i64 = h; }");
        assert!(has_ret);
        assert!(
            matches!(
                params.as_slice(),
                [
                    TypeNode::Simple(SimpleTypeKind::I32),
                    TypeNode::Simple(SimpleTypeKind::Bool)
                ]
            ),
            "{params:?}"
        );
        let (params, has_ret) = fn_type_shape("fn f() { let v: fn() = h; }");
        assert!(params.is_empty() && !has_ret);
    }

    /// A parameter may be named or ignored; the type is what is kept. Compound
    /// and nested function types are parameters like any other.
    #[test]
    fn a_fn_type_keeps_the_type_of_a_named_or_ignored_parameter() {
        let (params, _) =
            fn_type_shape("fn f() { let v: fn(left: i32, _: bool, mut n: u8) -> i32 = h; }");
        assert!(
            matches!(
                params.as_slice(),
                [
                    TypeNode::Simple(SimpleTypeKind::I32),
                    TypeNode::Simple(SimpleTypeKind::Bool),
                    TypeNode::Simple(SimpleTypeKind::U8)
                ]
            ),
            "{params:?}"
        );
        let (params, _) =
            fn_type_shape("fn f() { let v: fn([i32; 2], P, fn(bool) -> bool) -> i32 = h; }");
        assert!(
            matches!(
                params.as_slice(),
                [
                    TypeNode::Array { .. },
                    TypeNode::Custom(_),
                    TypeNode::Function { .. }
                ]
            ),
            "{params:?}"
        );
    }

    /// `self` is no parameter of a function type.
    #[test]
    fn a_fn_type_with_a_self_parameter_is_an_error() {
        let result = parse("fn f() { let v: fn(self, i32) -> i32 = h; }");
        let messages: Vec<&str> = result.errors.iter().map(|e| e.message.as_str()).collect();
        assert!(
            matches!(messages.as_slice(), [m] if m.starts_with("A function type has no `self` parameter")),
            "{messages:?}"
        );
    }

    #[test]
    fn lowers_generic_type() {
        let arena = lower("fn f() { let v: Vec i32' = x; }");
        match let_type(&arena) {
            TypeNode::Generic { base, params } => {
                assert_eq!(arena.ident_name(*base), "Vec");
                assert_eq!(params.len(), 1);
                assert_eq!(arena.ident_name(params[0]), "i32");
            }
            other => panic!("expected generic type, got {other:?}"),
        }
    }

    #[test]
    fn lowers_qualified_type() {
        let arena = lower("fn f() { let v: ns::Type = x; }");
        match let_type(&arena) {
            TypeNode::Qualified { qualifier, name } => {
                assert_eq!(qualifier.len(), 1);
                assert_eq!(arena.ident_name(qualifier[0]), "ns");
                assert_eq!(arena.ident_name(*name), "Type");
            }
            other => panic!("expected qualified type, got {other:?}"),
        }
    }

    #[test]
    fn lowers_multi_segment_qualified_type() {
        let arena = lower("fn f() { let v: lib::geom::Point = x; }");
        match let_type(&arena) {
            TypeNode::Qualified { qualifier, name } => {
                assert_eq!(qualifier.len(), 2);
                assert_eq!(arena.ident_name(qualifier[0]), "lib");
                assert_eq!(arena.ident_name(qualifier[1]), "geom");
                assert_eq!(arena.ident_name(*name), "Point");
            }
            other => panic!("expected qualified type, got {other:?}"),
        }
    }

    #[test]
    fn lowers_custom_type() {
        let arena = lower("fn f() { let v: MyType = x; }");
        match let_type(&arena) {
            TypeNode::Custom(id) => assert_eq!(arena.ident_name(*id), "MyType"),
            other => panic!("expected custom type, got {other:?}"),
        }
    }

    #[test]
    fn generic_leaf_in_qualified_type_reports_and_preserves_leaf() {
        // A `generic_name` leaf in a qualified type (`lib::geom::Point i32'`) is
        // not a supported feature, so it is rejected with a clear diagnostic. The
        // leaf's base identifier is still kept as the qualified type's leaf so the
        // written path (`lib::geom::Point`) is preserved rather than the qualifier
        // being mis-reported as the whole path.
        let result = parse("fn f() { let v: lib::geom::Point i32' = x; }");
        assert!(
            result
                .errors
                .iter()
                .any(|e| e.message.contains("generic type arguments are not supported")),
            "a generic leaf in a qualified type must be rejected, got: {:?}",
            result.errors
        );
        match let_type(&result.arena) {
            TypeNode::Qualified { qualifier, name } => {
                assert_eq!(qualifier.len(), 2, "qualifier keeps `lib::geom`");
                assert_eq!(result.arena.ident_name(qualifier[0]), "lib");
                assert_eq!(result.arena.ident_name(qualifier[1]), "geom");
                assert_eq!(
                    result.arena.ident_name(*name),
                    "Point",
                    "the generic base must be kept as the leaf"
                );
            }
            other => panic!("expected qualified type, got {other:?}"),
        }
    }

    // -- Location parity

    #[test]
    fn number_literal_location_is_sensible() {
        // `42` sits at byte offset 9 in `fn f() { 42; }`; offsets must form a
        // valid non-empty span on 1-based line 1.
        let src = "fn f() { 42; }";
        let arena = lower(src);
        let stmts = &arena[fn_body(&arena)].stmts;
        let Stmt::Expr(expr_id) = arena[stmts[0]].kind else {
            panic!("expected expression statement");
        };
        let loc = arena[expr_id].location;
        assert_eq!(loc.start_line, 1);
        assert!(loc.start_column >= 1);
        assert!(loc.offset_start < loc.offset_end);
        assert_eq!(
            &src[loc.offset_start as usize..loc.offset_end as usize],
            "42"
        );
    }

    #[test]
    fn source_file_location_spans_whole_input() {
        let src = "fn f() { }\n";
        let arena = lower(src);
        let files: Vec<_> = arena.source_files().collect();
        let loc = files[0].location;
        assert_eq!(loc.offset_start, 0);
        assert_eq!(loc.offset_end as usize, src.len());
        assert_eq!(loc.start_line, 1);
        assert_eq!(loc.start_column, 1);
    }

    // -- Resilience: error-recovery / fallback arms

    #[test]
    fn parse_recovers_from_member_access_without_name() {
        let result = parse("fn f() { a. }");
        // No panic, and the missing member name is reported.
        assert!(!result.errors.is_empty());
        // The arena still contains the function definition.
        assert_eq!(function_count(&result.arena), 1);
    }

    #[test]
    fn parse_recovers_from_qualified_name_without_name() {
        let result = parse("fn f() { a:: }");
        assert!(!result.errors.is_empty());
        assert_eq!(function_count(&result.arena), 1);
    }

    #[test]
    fn parse_recovers_from_array_type_without_element() {
        let result = parse("fn f() { let x: [ = 0; }");
        assert!(!result.errors.is_empty());
        assert_eq!(function_count(&result.arena), 1);
    }

    /// `[T]` is not an array type: the length is part of the type. The grammar
    /// accepts it so the parse recovers, and lowering used to give it a
    /// placeholder length with no diagnostic, so `let values: [i32] = [42];`
    /// compiled to a module (#385).
    #[test]
    fn an_array_type_without_a_length_is_an_error() {
        for source in [
            "fn f() { let values: [i32] = [42]; }",
            "fn f(values: [i32]) {}",
            "fn f() -> [bool] { return [true]; }",
            "fn f() { let grid: [[u8]; 2] = [[1], [2]]; }",
            "struct S { xs: [i64]; }",
        ] {
            let result = parse(source);
            let messages: Vec<&str> = result.errors.iter().map(|e| e.message.as_str()).collect();
            assert_eq!(
                messages,
                ["Array type is missing its length: an array type is written `[T; N]` with a \
                  positive length, such as `[i32; 4]`"],
                "{source}"
            );
        }
        // The error is at the type, and the rest of the file is still lowered.
        let result = parse("fn f() { let values: [i32] = [42]; }\nfn g() {}");
        assert_eq!(function_count(&result.arena), 2);
        let span = result.errors[0].span;
        assert_eq!((span.start_line, span.start_column), (1, 22));
    }

    /// The length is required inside a function type too, whose parameter and
    /// return types are lowered on their own path (#385, #392).
    #[test]
    fn an_array_type_without_a_length_in_a_function_type_is_an_error() {
        for source in [
            "fn main(cb: fn([i32]) -> i32) {}",
            "fn main(cb: fn(i32) -> [i32]) {}",
            "fn main(cb: fn(x: [i32]) -> i32) {}",
        ] {
            let result = parse(source);
            let messages: Vec<&str> = result.errors.iter().map(|e| e.message.as_str()).collect();
            assert_eq!(
                messages,
                ["Array type is missing its length: an array type is written `[T; N]` with a \
                  positive length, such as `[i32; 4]`"],
                "{source}"
            );
        }
        assert!(parse("fn main(cb: fn([i32; 2]) -> [i32; 2]) {}").errors.is_empty());
    }

    /// A well-formed array type draws no error, and a type with no element is
    /// reported once, as a missing element.
    #[test]
    fn the_missing_length_error_is_only_for_a_missing_length() {
        assert!(parse("fn f() { let values: [i32; 1] = [42]; }").errors.is_empty());
        // `[T;]` has its `;` and no length after it. The grammar reports the
        // missing expression there, and that one message covers the mistake.
        let dangling = parse("fn f() { let a: [i32;] = [1]; }");
        assert_eq!(dangling.errors.len(), 1, "{:?}", dangling.errors);
        assert!(
            !dangling.errors[0].message.contains("missing its length"),
            "{:?}",
            dangling.errors
        );
        let no_element = parse("fn f() { let x: [ = 0; }");
        assert!(
            no_element.errors.iter().all(|e| !e.message.contains("missing its length")),
            "{:?}",
            no_element.errors
        );
    }

    #[test]
    fn parse_recovers_from_truncated_operand() {
        let result = parse("fn f() { a +");
        assert!(!result.errors.is_empty());
    }

    /// The number of top-level function definitions across all source files.
    fn function_count(arena: &AstArena) -> usize {
        let ids: Vec<DefId> = arena.function_def_ids();
        ids.len()
    }
}
