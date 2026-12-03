use std::{env, path::PathBuf};

use tree_sitter_generate::{generate_parser_in_directory, OptLevel};

const DIALECTS: [&str; 3] = ["qvt_operational", "qvt_relations", "qvt_core"];

fn main() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest directory"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("build output directory"));
    env::set_current_dir(&manifest_dir).expect("change to package directory");

    for dialect in DIALECTS {
        let grammar_path = manifest_dir
            .join("grammars")
            .join(dialect)
            .join("grammar.js");
        let output_dir = out_dir.join(dialect).join("src");

        println!("cargo:rerun-if-changed={}", grammar_path.display());
        println!(
            "cargo:rerun-if-changed={}",
            manifest_dir.join("grammars/ocl/grammar.js").display()
        );
        println!(
            "cargo:rerun-if-changed={}",
            manifest_dir
                .join("grammars/upstream/generated")
                .join(dialect)
                .join("grammar.js")
                .display()
        );

        generate_parser_in_directory(
            grammar_path.parent().expect("grammar directory"),
            Some(output_dir.clone()),
            Some(grammar_path.clone()),
            tree_sitter::LANGUAGE_VERSION,
            None,
            Some("native"),
            true,
            OptLevel::default(),
        )
        .unwrap_or_else(|error| panic!("failed to generate {dialect} parser: {error}"));

        cc::Build::new()
            .file(output_dir.join("parser.c"))
            .include(&output_dir)
            .warnings(false)
            .compile(&format!("tree_sitter_{dialect}"));
    }
}
