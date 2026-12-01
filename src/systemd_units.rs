//! The systemd unit search shared by the policy write helper and the read-only status scan.
//!
//! `switch_elsewhere` must not write when systemd would load an operator or vendor switch, and
//! `policy_status` must report what that same search would load. Keeping path resolution here means
//! the two surfaces cannot disagree about roots, instance/template precedence or drop-in collisions.
//!
//! `systemd.unit(5)`: `/etc` drop-ins outrank `/run`, which outrank `/usr/lib`; for an instantiated
//! unit the instance `.d/` is read before the template `.d/`; a shared drop-in name is loaded only
//! from the highest-priority directory, while different names all apply in lexicographic order.
//! Unit files themselves are resolved by name first: an instance unit in any root beats a template
//! unit in a higher root.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub(crate) const TEMPLATE_UNIT: &str = "baft-tunnel@.service";

pub(crate) fn instance_unit(instance: &str) -> String {
    format!("baft-tunnel@{instance}.service")
}

/// The unit file systemd loads: the first regular instance unit in root order, otherwise the first
/// regular template unit. A non-regular candidate is an error, not a fall-through.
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

/// The effective drop-in files, except `managed`, in systemd's load order.
///
/// Roots are the outer loop and `[instance, template]` the inner loop, so a higher root wins a
/// shared name even when the lower copy is an instance drop-in and the higher copy is a template
/// drop-in. Different names all apply; they are returned in lexicographic name order. `managed` is
/// skipped before name selection, preserving the ADR-0057 rule that the helper never treats its own
/// file as an operator source while a same-named file in a lower root remains visible to the caller.
pub(crate) fn drop_in_files(
    roots: &[PathBuf],
    instance: &str,
    managed: &Path,
) -> Result<Vec<PathBuf>> {
    let instance = instance_unit(instance);
    let mut selected = BTreeMap::<String, PathBuf>::new();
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
                if path.extension().and_then(|ext| ext.to_str()) != Some("conf") || path == managed
                {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if selected.contains_key(name) {
                    continue;
                }
                if regular(&path)? {
                    selected.insert(name.to_owned(), path);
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
