//! Parallel folder search and size totals.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use walkdir::WalkDir;

/// System folders holding already-deleted files and restore points.
const SKIPPED: [&str; 2] = ["$recycle.bin", "system volume information"];

/// Lists one directory. Recursion is done by rayon tasks rather than by walkdir,
/// which is single-threaded, so that separate subtrees are read in parallel.
fn list(dir: &Path) -> walkdir::IntoIter {
    WalkDir::new(dir).min_depth(1).max_depth(1).into_iter()
}

pub struct Found {
    pub folders: Vec<PathBuf>,
    pub unreadable: u64,
}

/// Finds the topmost folders called `name` below `root`. Links and junctions
/// are neither matched nor followed, so nothing outside `root` is reached.
pub fn find_folders(root: &Path, name: &str) -> Found {
    struct Ctx {
        name: String,
        folders: Mutex<Vec<PathBuf>>,
        unreadable: AtomicU64,
    }

    fn walk<'s>(scope: &rayon::Scope<'s>, ctx: &'s Ctx, dir: PathBuf) {
        for entry in list(&dir) {
            let Ok(entry) = entry else {
                ctx.unreadable.fetch_add(1, Relaxed);
                continue;
            };
            if !entry.file_type().is_dir() {
                continue; // also excludes symlinks and junctions
            }
            let lower = entry.file_name().to_string_lossy().to_lowercase();
            if SKIPPED.contains(&lower.as_str()) {
                continue;
            }
            if lower == ctx.name {
                ctx.folders.lock().unwrap().push(entry.into_path());
            } else {
                let path = entry.into_path();
                scope.spawn(move |s| walk(s, ctx, path));
            }
        }
    }

    let ctx = Ctx {
        name: name.to_lowercase(),
        folders: Mutex::default(),
        unreadable: AtomicU64::new(0),
    };
    rayon::scope(|s| walk(s, &ctx, root.to_path_buf()));
    let mut folders = ctx.folders.into_inner().unwrap();
    folders.sort();
    Found {
        folders,
        unreadable: ctx.unreadable.into_inner(),
    }
}

pub struct Report {
    pub path: PathBuf,
    pub files: u64,
    pub bytes: u64,
    /// Entries that could not be read, so are missing from the totals.
    pub unreadable: u64,
}

/// Totals the files in each folder from directory metadata alone; no file is
/// opened. Links are not followed or counted.
pub fn measure_folders(folders: Vec<PathBuf>) -> Vec<Report> {
    #[derive(Default)]
    struct Totals {
        files: AtomicU64,
        bytes: AtomicU64,
        unreadable: AtomicU64,
    }

    fn walk<'s>(scope: &rayon::Scope<'s>, totals: &'s Totals, dir: PathBuf) {
        for entry in list(&dir) {
            let Ok((entry, meta)) = entry.and_then(|e| e.metadata().map(|m| (e, m))) else {
                totals.unreadable.fetch_add(1, Relaxed);
                continue;
            };
            if meta.is_dir() {
                let path = entry.into_path();
                scope.spawn(move |s| walk(s, totals, path));
            } else if meta.is_file() {
                totals.files.fetch_add(1, Relaxed);
                totals.bytes.fetch_add(meta.len(), Relaxed);
            }
        }
    }

    let totals: Vec<Totals> = folders.iter().map(|_| Totals::default()).collect();
    rayon::scope(|s| {
        for (folder, totals) in folders.iter().zip(&totals) {
            s.spawn(move |s| walk(s, totals, folder.clone()));
        }
    });
    folders
        .into_iter()
        .zip(totals)
        .map(|(path, totals)| Report {
            path,
            files: totals.files.into_inner(),
            bytes: totals.bytes.into_inner(),
            unreadable: totals.unreadable.into_inner(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("far-{tag}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Temp(dir)
        }
        fn file(&self, path: &str, data: &[u8]) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_topmost_exact_names_only() {
        let t = Temp::new("find");
        t.file("a/node_modules/x/node_modules/f", b"");
        t.file("b/c/Node_Modules/f", b"");
        t.file("node_modules_old/f", b"");
        t.file("d/node_modules", b"a file, not a folder");
        t.file("$Recycle.Bin/node_modules/f", b"");
        let found = find_folders(&t.0, "NODE_modules");
        assert_eq!(
            found.folders,
            [t.0.join("a/node_modules"), t.0.join("b/c/Node_Modules")]
        );
        assert_eq!(found.unreadable, 0);
    }

    #[test]
    fn junctions_are_not_matched_or_followed() {
        let t = Temp::new("link");
        t.file("outside/node_modules/f", b"");
        fs::create_dir_all(t.0.join("root")).unwrap();
        for (link, target) in [
            ("link", "outside"),
            ("node_modules", "outside\\node_modules"),
        ] {
            let ok = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(t.0.join("root").join(link))
                .arg(t.0.join(target))
                .output()
                .unwrap();
            assert!(ok.status.success());
        }
        assert!(
            find_folders(&t.0.join("root"), "node_modules")
                .folders
                .is_empty()
        );
    }

    #[test]
    fn measures_each_folder_separately() {
        let t = Temp::new("size");
        t.file("a/one", &[0; 10]);
        t.file("a/sub/deep/two", &[0; 5]);
        t.file("b/three", &[0; 7]);
        fs::create_dir_all(t.0.join("empty")).unwrap();
        let reports = measure_folders(["a", "b", "empty"].map(|d| t.0.join(d)).to_vec());
        let totals: Vec<_> = reports
            .iter()
            .map(|r| (r.files, r.bytes, r.unreadable))
            .collect();
        assert_eq!(totals, [(2, 15, 0), (1, 7, 0), (0, 0, 0)]);
    }
}
