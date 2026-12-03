pub(crate) mod analysis;
pub(crate) mod dialect;
pub(crate) mod grammar;
mod lsp;

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    lsp::run()
}
