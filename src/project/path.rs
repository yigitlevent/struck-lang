use std::path::Path;

use super::ProjectError;

/// Derive a module path from an already-normalized source path.
pub fn module_path_for_source(source_path: &str) -> Result<Vec<String>, ProjectError> {
    let path = Path::new(source_path);
    let mut components: Vec<&str> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();

    if let Some(last) = components.last_mut() {
        *last = last.split('.').next().unwrap_or(last);
    }

    let mut result = Vec::new();
    for component in &components {
        if is_module_identifier(component) {
            result.push(component.to_string());
        }
    }

    if result.is_empty() {
        return Err(ProjectError::InvalidSourcePath {
            path: source_path.to_string(),
            reason: "source path resolves to an empty module path",
        });
    }

    Ok(result)
}

/// Normalize a source path relative to the project root.
pub fn normalize_source_path(path: &str) -> Result<String, ProjectError> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return Err(ProjectError::InvalidSourcePath {
            path: path.to_string(),
            reason: "expected a non-empty relative path using `/`",
        });
    }

    let parts = path.split('/');
    let mut output_parts: Vec<String> = Vec::new();

    for part in parts {
        if part == "." {
            continue;
        }
        if part == ".." {
            if output_parts.is_empty() || !is_module_identifier(output_parts.last().unwrap()) {
                return Err(ProjectError::InvalidSourcePath {
                    path: path.to_string(),
                    reason: "traversing up above the project root is not allowed",
                });
            }
            output_parts.pop();
            continue;
        }
        // Check the stem, not the extension: `main.sr` is checked as `main`.
        let stem = part.split_once('.').map_or(part, |(stem, _)| stem);
        if !is_module_identifier(stem) {
            return Err(ProjectError::InvalidSourcePath {
                path: path.to_string(),
                reason: "path component is not a valid identifier",
            });
        }
        output_parts.push(part.to_string());
    }

    if output_parts.is_empty() {
        return Err(ProjectError::InvalidSourcePath {
            path: path.to_string(),
            reason: "path component is not a valid identifier",
        });
    }

    Ok(output_parts.join("/"))
}

/// Check whether a string is a valid module identifier (not a keyword).
pub(super) fn is_module_identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_')
        || first == b'_' && bytes.all(|b: u8| b == b'_')
    {
        return false;
    }
    if !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
        return false;
    }
    !crate::lexer::is_reserved_word(value)
}

/// Recursively collect source file paths under a directory.
///
/// Skips dotfiles, symlinks, and files without one of `allowed_exts`.
pub(super) fn collect_source_paths(
    directory: &std::path::Path,
    allowed_exts: &[&str],
    paths: &mut Vec<std::path::PathBuf>,
) -> Result<(), ProjectError> {
    let entries = std::fs::read_dir(directory).map_err(|e| ProjectError::Io {
        operation: "list project directory",
        path: directory.to_path_buf(),
        message: e.to_string(),
    })?;
    let mut entries = entries
        .map(|entry| {
            entry.map_err(|e| ProjectError::Io {
                operation: "read directory entry",
                path: directory.to_path_buf(),
                message: e.to_string(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let file_type = entry.file_type().map_err(|e| ProjectError::Io {
            operation: "inspect directory entry",
            path: entry.path(),
            message: e.to_string(),
        })?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_source_paths(&path, allowed_exts, paths)?;
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|ext| allowed_exts.iter().any(|e| ext == *e))
        {
            paths.push(path);
        }
    }
    Ok(())
}
