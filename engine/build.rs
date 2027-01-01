use std::process;

use parol::{ParolErrorReporter, build::Builder, parol_runtime::Report};

fn main() {
    println!("cargo:rerun-if-changed=orders.par");
    if let Err(err) = Builder::with_explicit_output_dir("src/parser")
        .grammar_file("orders.par")
        .expanded_grammar_output_file("../../orders-exp.par")
        .parser_output_file("generated_parser.rs")
        .actions_output_file("grammar_trait.rs")
        .user_type_name("OrdersGrammar")
        .user_trait_module_name("parser::grammar")
        .trim_parse_tree()
        .generate_parser()
    {
        ParolErrorReporter::report_error(&err, "orders.par").unwrap_or_default();
        process::exit(1);
    }
}
