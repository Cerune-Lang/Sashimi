//! Ceruneが生成する限定されたASMを命令バイトへ符号化します。
//! ソースの意味解析は繰り返さず、外部アセンブラへフォールバックしません。
pub(crate) mod encode;
mod format;
mod parse;
pub mod program;
#[cfg(test)]
mod tests;

use super::Target;
use crate::diagnostic::Diagnostic;

#[derive(Debug)]
struct Symbol<'a> {
    name: std::borrow::Cow<'a, str>,
    section: Option<usize>,
    offset: usize,
    global: bool,
}

/// Describes the target of the four-byte displacement before object layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FixupKind {
    Direct,
    Branch,
    GotEntry,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Fixup {
    offset: usize,
    symbol: String,
    addend: i64,
    kind: FixupKind,
}

struct Object<'a> {
    sections: [Vec<u8>; 3],
    alignments: [usize; 3],
    include_data: bool,
    symbols: Vec<Symbol<'a>>,
    relocations: Vec<Fixup>,
}

pub(super) fn assemble(assembly: &str, target: Target) -> Result<Vec<u8>, Diagnostic> {
    let object = parse::assemble(assembly).map_err(|message| {
        Diagnostic::without_span(format!("native object encoding failed: {message}"))
    })?;
    format::write(&object, target).map_err(Diagnostic::without_span)
}
