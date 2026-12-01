//! Shared systemd unit and drop-in resolution for policy writes and status.
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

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
            let paths = collect_paths(entries, |entry| entry.path())
                .with_context(|| format!("read {}", dir.display()))?;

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

fn collect_paths<T, I, F>(entries: I, to_path: F) -> std::io::Result<Vec<PathBuf>>
where
    I: IntoIterator<Item = std::io::Result<T>>,
    F: Fn(T) -> PathBuf,
{
    let mut paths = entries
        .into_iter()
        .map(|entry| entry.map(&to_path))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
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
        let base = std::env::temp_dir().join(format!(
            "baft-systemd-units-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let roots = crate::tunnel_helper::SYSTEMD_UNIT_ROOTS
            .iter()
            .map(|root| base.join(root.trim_start_matches('/')))
            .collect::<Vec<_>>();
        for root in &roots {
            std::fs::create_dir_all(root).unwrap();
        }
        (base, roots)
    }

    fn root_for(roots: &[PathBuf], real: &str) -> PathBuf {
        roots
            .iter()
            .find(|path| path.ends_with(real.trim_start_matches('/')))
            .unwrap()
            .clone()
    }

    #[test]
    fn higher_root_template_drop_in_shadows_lower_root_instance_copy() {
        let (_base, roots) = fixture("cross-root");
        let high = root_for(&roots, "/etc/systemd/system")
            .join("baft-tunnel@.service.d/20-shared.conf");
        let low = root_for(&roots, "/usr/lib/systemd/system")
            .join("baft-tunnel@edge.service.d/20-shared.conf");
        std::fs::create_dir_all(high.parent().unwrap()).unwrap();
        std::fs::create_dir_all(low.parent().unwrap()).unwrap();
        std::fs::write(&high, b"high").unwrap();
        std::fs::write(&low, b"low").unwrap();

        let files = drop_in_files(&roots, "edge", Path::new("/managed")).unwrap();
        assert_eq!(files, vec![high]);
    }

    #[test]
    fn system_control_root_shadows_persistent_system_root() {
        let (_base, roots) = fixture("system-control");
        let control = root_for(&roots, "/etc/systemd/system.control")
            .join("baft-tunnel@edge.service.d/20-shared.conf");
        let persistent = root_for(&roots, "/etc/systemd/system")
            .join("baft-tunnel@edge.service.d/20-shared.conf");
        std::fs::create_dir_all(control.parent().unwrap()).unwrap();
        std::fs::create_dir_all(persistent.parent().unwrap()).unwrap();
        std::fs::write(&control, b"control").unwrap();
        std::fs::write(&persistent, b"persistent").unwrap();

        let files = drop_in_files(&roots, "edge", Path::new("/managed")).unwrap();
        assert_eq!(files, vec![control]);
    }

    #[test]
    fn non_utf8_conf_filename_is_preserved_and_selected() {
        let (_base, roots) = fixture("non-utf8");
        let dir = root_for(&roots, "/usr/lib/systemd/system")
            .join("baft-tunnel@edge.service.d");
        std::fs::create_dir_all(&dir).unwrap();
        let name = OsString::from_vec(vec![0xff, b'.', b'c', b'o', b'n', b'f']);
        let path = dir.join(name);
        std::fs::write(&path, b"raw").unwrap();

        let files = drop_in_files(&roots, "edge", Path::new("/managed")).unwrap();
        assert_eq!(files, vec![path]);
    }

    #[test]
    fn iterator_errors_are_not_silently_ignored() {
        let entries = vec![
            Ok(PathBuf::from("/first.conf")),
            Err(std::io::Error::other("injected read_dir iterator failure")),
        ];
        assert!(collect_paths(entries, |path| path).is_err());
    }

    #[test]
    fn directory_open_errors_are_not_silently_ignored() {
        let (_base, roots) = fixture("not-directory");
        let path = root_for(&roots, "/run/systemd/system")
            .join("baft-tunnel@edge.service.d");
        std::fs::write(&path, b"not a directory").unwrap();
        assert!(drop_in_files(&roots, "edge", Path::new("/managed")).is_err());
    }
}
