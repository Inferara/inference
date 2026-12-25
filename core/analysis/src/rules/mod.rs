pub mod arith_mode_changes_nothing;
pub mod arith_mode_governs_nothing;
pub mod array_index_64bit;
pub mod array_index_const_oob;
pub mod array_index_not_proven;
pub mod array_uzumaki_as_argument;
pub mod assert_always_fails;
pub mod compound_literal_as_argument;
pub mod break_inside_nondet_block;
pub mod call_in_compound_comparison;
pub mod break_outside_loop;
pub mod combined_unary_operators;
pub mod compound_literal_member_assign;
pub mod compound_literal_position;
pub mod compound_return_call_assignment;
pub mod compound_return_call_position;
pub mod const_in_spec;
pub mod constant_arithmetic_overflow;
pub mod conversion_always_traps;
pub mod dead_code;
pub mod duplicate_local_name;
pub mod empty_enum_definition;
pub mod empty_struct_definition;
pub mod extern_function_call;
pub mod extern_mut_argument;
pub mod fieldless_struct_value;
pub mod generic_not_supported;
pub mod infinite_loop_without_break;
pub mod literal_out_of_range;
pub mod method_call_chain_compound;
pub mod method_never_accesses_self;
pub mod missing_return;
pub mod negated_uzumaki;
pub mod nested_compound_depth;
pub mod nondet_outside_spec;
pub mod param_words_exceeded;
/// Not a rule: the shared vocabulary of value positions the value-rejecting
/// rules name in their messages.
pub(crate) mod position;
pub mod recursion;
pub mod reserved_export_name;
pub mod return_inside_loop;
pub mod return_inside_nondet_block;
pub mod shift_count_out_of_range;
pub mod spaced_negative_literal;
pub mod stack_depth;
pub mod standalone_uzumaki;
pub mod static_data_footprint;
pub mod string_not_supported;
pub mod struct_uzumaki_as_argument;
pub mod uninitialized_variable;
pub mod unit_as_value;
pub mod unnamed_parameter;
pub mod uzumaki_in_reassignment;
pub mod uzumaki_on_compound_array_element;
pub mod uzumaki_on_compound_field;
pub mod uzumaki_on_nested_struct;
pub mod uzumaki_on_struct_in_array;
pub mod unsupported_compound_return_expr;
pub mod uzumaki_outside_nondet_block;
pub mod visibility_inside_spec;

use arith_mode_changes_nothing::ArithModeChangesNothing;
use arith_mode_governs_nothing::ArithModeGovernsNothing;
use array_index_64bit::ArrayIndex64Bit;
use array_index_const_oob::ArrayIndexConstOob;
use array_index_not_proven::ArrayIndexNotProven;
use array_uzumaki_as_argument::ArrayUzumakiAsArgument;
use assert_always_fails::AssertAlwaysFails;
use compound_literal_as_argument::CompoundLiteralAsArgument;
use break_inside_nondet_block::BreakInsideNonDetBlock;
use break_outside_loop::BreakOutsideLoop;
use call_in_compound_comparison::CallInCompoundComparison;
use combined_unary_operators::CombinedUnaryOperators;
use compound_literal_member_assign::CompoundLiteralMemberAssign;
use compound_literal_position::CompoundLiteralPosition;
use compound_return_call_assignment::CompoundReturnCallAssignment;
use compound_return_call_position::CompoundReturnCallPosition;
use const_in_spec::ConstInSpecNotSupported;
use constant_arithmetic_overflow::ConstantArithmeticOverflow;
use conversion_always_traps::ConversionAlwaysTraps;
use dead_code::DeadCode;
use duplicate_local_name::DuplicateLocalName;
use empty_enum_definition::EmptyEnumDefinition;
use empty_struct_definition::EmptyStructDefinition;
use extern_function_call::ExternFunctionCall;
use extern_mut_argument::ExternMutArgument;
use fieldless_struct_value::FieldLessStructValue;
use generic_not_supported::GenericNotSupported;
use infinite_loop_without_break::InfiniteLoopWithoutBreak;
use literal_out_of_range::LiteralOutOfRange;
use method_call_chain_compound::MethodCallChainCompound;
use method_never_accesses_self::MethodNeverAccessesSelf;
use missing_return::MissingReturn;
use negated_uzumaki::NegatedUzumaki;
use nested_compound_depth::NestedCompoundDepth;
use nondet_outside_spec::NonDetOutsideSpec;
use param_words_exceeded::ParamWordsExceeded;
use recursion::RecursionDetected;
use reserved_export_name::ReservedExportName;
use return_inside_loop::ReturnInsideLoop;
use return_inside_nondet_block::ReturnInsideNonDetBlock;
use shift_count_out_of_range::ShiftCountOutOfRange;
use spaced_negative_literal::SpacedNegativeLiteral;
use stack_depth::StackDepthExceeded;
use standalone_uzumaki::StandaloneUzumaki;
use static_data_footprint::StaticDataExceedsMemory;
use string_not_supported::StringNotSupported;
use struct_uzumaki_as_argument::StructUzumakiAsArgument;
use uninitialized_variable::UninitializedVariable;
use unit_as_value::UnitAsValue;
use unnamed_parameter::UnnamedParameter;
use uzumaki_in_reassignment::UzumakiInReassignment;
use uzumaki_on_compound_array_element::UzumakiOnCompoundArrayElement;
use uzumaki_on_compound_field::UzumakiOnCompoundField;
use uzumaki_on_nested_struct::UzumakiOnNestedStruct;
use uzumaki_on_struct_in_array::UzumakiOnStructInArray;
use unsupported_compound_return_expr::UnsupportedCompoundReturnExpr;
use uzumaki_outside_nondet_block::UzumakiOutsideNonDetBlock;
use visibility_inside_spec::VisibilityInsideSpec;

/// Returns all registered analysis rules.
///
/// Adding a new rule:
/// 1. Create `rules/new_rule.rs` using the `rule!` macro
/// 2. Add `pub mod new_rule;` above
/// 3. Add `&NewRule` to the slice below
#[must_use = "returns all registered analysis rules"]
pub fn all_rules() -> &'static [&'static dyn crate::rule::Rule] {
    &[
        &BreakOutsideLoop,
        &BreakInsideNonDetBlock,
        &ReturnInsideLoop,
        &InfiniteLoopWithoutBreak,
        &ReturnInsideNonDetBlock,
        &UzumakiOutsideNonDetBlock,
        &MissingReturn,
        &StandaloneUzumaki,
        &EmptyEnumDefinition,
        &MethodNeverAccessesSelf,
        &EmptyStructDefinition,
        &CompoundLiteralAsArgument,
        &ArrayUzumakiAsArgument,
        &CompoundLiteralPosition,
        &CompoundReturnCallPosition,
        &CompoundReturnCallAssignment,
        &MethodCallChainCompound,
        &ArrayIndex64Bit,
        &DeadCode,
        &LiteralOutOfRange,
        &UzumakiInReassignment,
        &ExternFunctionCall,
        &UninitializedVariable,
        &NestedCompoundDepth,
        &UzumakiOnNestedStruct,
        &UzumakiOnStructInArray,
        &CompoundLiteralMemberAssign,
        &UnsupportedCompoundReturnExpr,
        &ConstInSpecNotSupported,
        &CombinedUnaryOperators,
        &VisibilityInsideSpec,
        &RecursionDetected,
        &StackDepthExceeded,
        &ArrayIndexConstOob,
        &UzumakiOnCompoundField,
        &StructUzumakiAsArgument,
        &UzumakiOnCompoundArrayElement,
        &DuplicateLocalName,
        &NonDetOutsideSpec,
        &ReservedExportName,
        &ShiftCountOutOfRange,
        &FieldLessStructValue,
        &SpacedNegativeLiteral,
        &ExternMutArgument,
        &StringNotSupported,
        &UnitAsValue,
        &UnnamedParameter,
        &GenericNotSupported,
        &ConstantArithmeticOverflow,
        &ArithModeGovernsNothing,
        &ArithModeChangesNothing,
        &ParamWordsExceeded,
        &ArrayIndexNotProven,
        &AssertAlwaysFails,
        &StaticDataExceedsMemory,
        &ConversionAlwaysTraps,
        &NegatedUzumaki,
        &CallInCompoundComparison,
    ]
}
