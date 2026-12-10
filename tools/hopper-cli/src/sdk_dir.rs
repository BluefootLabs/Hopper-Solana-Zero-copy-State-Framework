use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

// Build outside the destination. Renaming a complete nonempty directory makes
// concurrent publishers compete on one filesystem operation.
pub(crate) struct Staging {
    path: PathBuf,
    published: bool,
}

impl Staging {
    pub(crate) fn new(parent: &Path, destination: &Path) -> io::Result<Self> {
        loop {
            let mut nonce = [0u8; 16];
            getrandom::getrandom(&mut nonce).map_err(|err| io::Error::other(err.to_string()))?;
            let path = parent.join(format!(".hopper-sdk-{:032x}", u128::from_le_bytes(nonce)));
            if path == destination {
                continue;
            }
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        published: false,
                    })
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
    }
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn publish(&mut self, destination: &Path) -> io::Result<()> {
        fs::rename(&self.path, destination)?;
        self.published = true;
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn empty_or_missing(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && fs::read_dir(path)?.next().transpose()?.is_none() => Ok(true),
        Ok(_) => Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "SDK destination must be a new or empty directory",
        )),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

pub(super) fn write(destination: &Path, files: Vec<(&str, String)>) -> io::Result<()> {
    if files.is_empty() || destination.file_name().is_none() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "expected SDK modules and a named destination directory",
        ));
    }
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    empty_or_missing(destination)?;
    let mut stage = Staging::new(parent, destination)?;
    for (name, contents) in files {
        let file_name = Path::new(name);
        if file_name.file_name() != Some(file_name.as_os_str()) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "SDK modules must be simple file names",
            ));
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(stage.path.join(name))?
            .write_all(contents.as_bytes())?;
    }
    #[cfg(windows)]
    if empty_or_missing(destination)? {
        // Windows cannot rename a directory over an existing empty directory.
        // remove_dir refuses any directory that acquired a file in the meantime.
        match fs::remove_dir(destination) {
            Ok(()) => {
                if let Err(err) = stage.publish(destination) {
                    // Restore the empty destination if no peer published meanwhile.
                    let _ = fs::create_dir(destination);
                    return Err(err);
                }
                return Ok(());
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    stage.publish(destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Staging {
        Staging::new(&std::env::temp_dir(), Path::new("")).unwrap()
    }

    #[test]
    fn compile_directory_options_validate_before_target_dispatch_and_keep_lint() {
        let parse = |target, args: &[&str]| {
            super::super::parse_compile_options(
                target,
                &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            )
        };
        let opts = parse("ts", &["--out-dir", "client", "--lint-fail-on-warn"]).unwrap();
        assert_eq!(opts.out_dir.as_deref(), Some(Path::new("client")));
        assert!(opts.lint && opts.lint_fail_on_warn);
        assert!(parse("ts", &["--out", "bundle.ts", "--force"]).is_ok());
        assert!(parse("ts", &[]).is_ok());
        for (target, args) in [
            (
                "manifest",
                vec!["--package", "vault", "--out-dir", "client"],
            ),
            ("kt", vec!["--out-dir", "client"]),
            ("ts", vec!["--out-dir", "client", "--out", "bundle"]),
            ("ts", vec!["--out-dir", "client", "--force"]),
            ("ts", vec!["--out-dir", "one", "--out-dir", "two"]),
            ("ts", vec!["--out-dir", "--lint"]),
            ("ts", vec!["--out-dir"]),
        ] {
            assert!(parse(target, &args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn exports_to_new_or_empty_destinations_and_leaves_existing_files_alone() {
        let root = fixture();
        let dest = root.path.join("nested").join("sdk");
        let modules = || {
            vec![
                ("index.ts", "export {};".into()),
                ("types.ts", "type A = never;".into()),
            ]
        };
        write(&dest, modules()).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("index.ts")).unwrap(),
            "export {};"
        );
        assert!(write(&dest, vec![("index.ts", "changed".into())]).is_err());
        assert_eq!(
            fs::read_to_string(dest.join("index.ts")).unwrap(),
            "export {};"
        );
        let empty = root.path.join("empty");
        fs::create_dir(&empty).unwrap();
        write(&empty, modules()).unwrap();
        assert_eq!(fs::read_dir(&empty).unwrap().count(), 2);
    }

    #[test]
    fn failed_staging_keeps_the_original_destination_and_cleans_up() {
        let root = fixture();
        let dest = root.path.join("empty");
        fs::create_dir(&dest).unwrap();
        for bad in ["one.ts", "../escape.ts"] {
            assert!(write(
                &dest,
                vec![("one.ts", "first".into()), (bad, "second".into())]
            )
            .is_err());
            assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
            assert_eq!(fs::read_dir(&root.path).unwrap().count(), 1);
        }
        let existing = root.path.join("file");
        fs::write(&existing, "keep").unwrap();
        assert!(write(&existing, vec![("index.ts", "unused".into())]).is_err());
        assert_eq!(fs::read_to_string(existing).unwrap(), "keep");
    }

    #[test]
    fn concurrent_exports_publish_one_complete_generation() {
        let root = fixture();
        let dest = root.path.join("empty");
        fs::create_dir(&dest).unwrap();
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let launch = |content: &'static str| {
                let start = &start;
                let dest = &dest;
                scope.spawn(move || {
                    start.wait();
                    write(
                        dest,
                        vec![("index.ts", content.into()), ("types.ts", content.into())],
                    )
                })
            };
            let first = launch("first");
            let second = launch("second");
            assert_ne!(
                first.join().unwrap().is_ok(),
                second.join().unwrap().is_ok()
            );
        });
        assert_eq!(
            fs::read(dest.join("index.ts")).unwrap(),
            fs::read(dest.join("types.ts")).unwrap()
        );
        assert_eq!(fs::read_dir(&root.path).unwrap().count(), 1);
    }
}
