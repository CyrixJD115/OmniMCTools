//! Reversible record changes. Java edits rewrite whole regions. Bedrock
//! edits (including deletes) commit in a single LevelDB batch.

use std::path::PathBuf;

use crate::{EditError, EditWorld, Result, Undo, java};

pub(crate) type Records = Vec<(Vec<u8>, Option<Vec<u8>>)>;
pub(crate) type Regions = Vec<(PathBuf, Vec<u8>)>;

/// Roll back already written regions if an edit, undo, or redo fails.
pub(crate) fn reversible<T>(f: impl FnOnce(&mut Regions) -> Result<T>) -> Result<(T, Regions)> {
    let mut previous = Regions::new();
    match f(&mut previous) {
        Ok(value) => Ok((value, previous)),
        Err(error) => {
            let mut failures = Vec::new();
            for (path, bytes) in previous.iter().rev() {
                if let Err(e) = java::write_atomic(path, bytes) {
                    failures.push(format!("{} ({e})", path.display()));
                }
            }
            if failures.is_empty() {
                return Err(error);
            }
            Err(EditError::Other(format!("{error}. Rollback failed for {}. Discard this workspace.", failures.join(", "))))
        }
    }
}

/// Restore an edit and retain the exact overwritten records for redo.
/// Applying the returned history entry again reverses the restoration.
pub fn swap(w: &EditWorld, u: &Undo) -> Result<Undo> {
    match (w, u) {
        (EditWorld::Bedrock(b), Undo::Bedrock(changes)) => {
            let mut previous = Records::with_capacity(changes.len());
            for (key, _) in changes {
                previous.push((key.clone(), b.raw_get(key)?));
            }
            b.raw_update(changes)?;
            Ok(Undo::Bedrock(previous))
        }
        (EditWorld::Java(_), Undo::Java(files)) => {
            let (_, previous) = reversible(|previous| {
                for (path, bytes) in files {
                    let old = std::fs::read(path)?;
                    java::write_atomic(path, bytes)?;
                    previous.push((path.clone(), old));
                }
                Ok(())
            })?;
            Ok(Undo::Java(previous))
        }
        _ => Err(EditError::Other("undo data belongs to the other edition".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_after_first_region_rolls_back_changes() {
        let path = std::env::temp_dir().join(format!("omt-region-recovery-{}.mca", std::process::id()));
        std::fs::write(&path, b"original").unwrap();
        let result = reversible(|previous| {
            previous.push((path.clone(), std::fs::read(&path)?));
            java::write_atomic(&path, b"updated")?;
            Err::<(), _>(EditError::Cancelled)
        });
        assert!(matches!(result, Err(EditError::Cancelled)));
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        std::fs::remove_file(path).unwrap();
    }
}
