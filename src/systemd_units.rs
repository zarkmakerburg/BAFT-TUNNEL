//! Shared systemd unit and drop-in resolution for policy writes and status.
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub(crate) const TEMPLATE_UNIT: &str = "baft-tunnel@.service";

pub(crate) fn instance_unit(instance: &str) -> String {
    format!("baft-tunnel@{instance}.service")
}

/// Resolve the unit file systemd loads: an instance unit anywhere in root order wins over
/// every template unit; the first regular candidate wins within that unit-name class.
pub(crate) fn effective_unit(roots: &[PathBuf], instance: &str) -> Result<Option<PathBuf>> {
    let instance = instance_unit(instance);
    for unit in [instance.as_str(), TEMPLATE_UNIT] {
        for root in roots {
            let path = root.join(unit);
            if regular(&path)? {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}

/// Return effective .conf drop-ins in lexicographic filename order.
/// Higher-priority roots win duplicate raw filenames across instance/template directories.
/// Directory-open and per-entry iteration failures are errors, never an empty scan.
pub(crate) fn drop_in_files(
    roots: &[PathBuf],
    instance: &str,
    managed: &Path,
) -> Result<Vec<PathBuf>> {
    let instance = instance_unit(instance);
    let mut selected = BTreeMap::<OsString, PathBuf>::new();

    // systemd walks lookup roots first, then instance and template drop-in directories per root.
    for root in roots {
        for unit in [instance.as_str(), TEMPLATE_UNIT] {
            let dir = root.join(format!("{unit}.d"));
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("read {}", dir.display()));
                }
            };
            let mut paths: Vec<PathBuf> = entries
                .collect::<std::io::Result<Vec<_>>>()
                .with_context(|| format!("read {}", dir.display()))?
                .into_iter()
                .map(|entry| entry.path())
                .collect();
            paths.sort();

            for path in paths {
                if path.extension() != Some(OsStr::new("conf")) || path == managed {
                    continue;
                }
                let Some(name) = path.file_name().map(OsStr::to_os_string) else {
                    continue;
                };
                if selected.contains_key(&name) {
                    continue;
                }
                if regular(&path)? {
                    selected.insert(name, path);
                }
            }
        }
    }
    Ok(selected.into_values().collect())
}

fn regular(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => bail!("{} is not a regular file; refusing", path.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("inspect {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    fn fixture(tag: &str) -> (PathBuf, Vec<PathBuf>) {
        let base = std::env::temp_dir().join(format!("baft-systemd-units-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let roots = ["etc/systemd/system", "run/systemd/system", "usr/lib/systemd/system"]
            .into_iter()
            .map(|root| base.join(root))
            .collect::<Vec<_>>();
        for root in &roots {
            std::fs::create_dir_all(root).unwrap();
        }
        (base, roots)
    }

    #[test]
    fn higher_root_template_drop_in_shadows_lower_root_instance_copy() {
        let (_base, roots) = fixture("cross-root");
        let high = roots[0].join("baft-tunnel@.service.d/20-shared.conf");
        let low = roots[2].join("baft-tunnel@edge.service.d/20-shared.conf");
        std::fs::create_dir_all(high.parent().unwrap()).unwrap();
        std::fs::create_dir_all(low.parent().unwrap()).unwrap();
        std::fs::write(&high, b"high").unwrap();
        std::fs::write(&low, b"low").unwrap();

        let files = drop_in_files(&roots, "edge", Path::new("/managed")).unwrap();
        assert_eq!(files, vec![high]);
    }

    #[test]
    fn non_utf8_conf_filename_is_preserved_and_selected() {
        let (_base, roots) = fixture("non-utf8");
        let dir = roots[2].join("baft-tunnel@edge.service.d");
        std::fs::create_dir_all(&dir).unwrap();
        let name = OsString::from_vec(vec![0xff, b'.', b'c', b'o', b'n', b'f']);
        let path = dir.join(name);
        std::fs::write(&path, b"raw").unwrap();

        let files = drop_in_files(&roots, "edge", Path::new("/managed")).unwrap();
        assert_eq!(files, vec![path]);
    }

    #[test]
    fn directory_and_iterator_errors_are_not_silently_ignored() {
        let (_base, roots) = fixture("not-directory");
        let path = roots[1].join("baft-tunnel@edge.service.d");
        std::fs::write(&path, b"not a directory").unwrap();
        assert!(drop_in_files(&roots, "edge", Path::new("/managed")).is_err());
    }
}
