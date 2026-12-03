fn main() {
    if let Err(error) = qvt_lsp::run() {
        eprintln!("qvt-lsp: {error}");
        std::process::exit(1);
    }
}
