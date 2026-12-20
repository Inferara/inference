#[allow(clippy::module_inception)]
mod type_checker;

mod arith_mode;
mod array_tests;
mod associated_functions;
mod cast;
mod coverage;
mod duplicate_method;
mod duplicate_parameter_name;
mod duplicate_type_parameter_name;
mod error_recovery;
mod extern_binding;
mod extern_index;
mod extern_name_collision;
mod features;
mod literal_typing;
mod module_consts;
mod multi_file;
mod multi_file_matrix;
mod named_call_arguments;
mod pow_rejection;
mod self_parameter_position;
mod spec_type_collision_diagnostics;
mod struct_tests;
mod type_info_tests;
mod type_spelling;
mod wide_integers;
