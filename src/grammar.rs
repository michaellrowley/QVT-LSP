use tree_sitter::Language;
use tree_sitter_language::LanguageFn;

use crate::dialect::Dialect;

unsafe extern "C" {
    fn tree_sitter_qvt_operational() -> *const ();
    fn tree_sitter_qvt_relations() -> *const ();
    fn tree_sitter_qvt_core() -> *const ();
}

const OPERATIONAL: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_qvt_operational) };
const RELATIONS: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_qvt_relations) };
const CORE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_qvt_core) };

pub fn language(dialect: Dialect) -> Language {
    match dialect {
        Dialect::Operational => OPERATIONAL.into(),
        Dialect::Relations => RELATIONS.into(),
        Dialect::Core => CORE.into(),
    }
}
