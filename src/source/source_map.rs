use std::collections::BTreeMap;
use std::fmt;

use super::span::Span;
use super::{LineColumn, SourceFile, SourceRange};

#[derive(Clone, Debug, Default)]
pub struct SourceMap {
    files: BTreeMap<String, SourceFile>,
}

impl SourceMap {
    pub fn from_sources(
        sources: impl IntoIterator<Item = SourceFile>,
    ) -> Result<Self, DuplicateSourcePath> {
        let mut map = Self::default();
        for source in sources {
            map.insert(source)?;
        }
        Ok(map)
    }

    pub fn insert(&mut self, source: SourceFile) -> Result<(), DuplicateSourcePath> {
        let path = source.path().to_owned();
        if self.files.contains_key(&path) {
            return Err(DuplicateSourcePath(path));
        }
        self.files.insert(path, source);
        Ok(())
    }

    pub fn get(&self, path: &str) -> Option<&SourceFile> {
        self.files.get(path)
    }

    pub fn files(&self) -> impl Iterator<Item = &SourceFile> {
        self.files.values()
    }

    pub fn slice(&self, range: &SourceRange) -> Option<&str> {
        self.get(&range.path)?
            .slice(Span::new(range.start_byte, range.end_byte)?)
    }

    pub fn line_column(&self, range: &SourceRange) -> Option<LineColumn> {
        self.get(&range.path)?.line_column(range.start_byte)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateSourcePath(pub String);

impl fmt::Display for DuplicateSourcePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "source path `{}` is already in the source map",
            self.0
        )
    }
}

impl std::error::Error for DuplicateSourcePath {}
