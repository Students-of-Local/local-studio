use std::ffi::OsString;
use std::hash::{DefaultHasher, Hasher as _};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

const HELD: &str = ".jj";

pub(crate) struct Swap {
    folder: PathBuf,
    stage: PathBuf,
    moved: Vec<Moved>,
}

struct Moved {
    path: PathBuf,
    old: bool,
    new: Option<u64>,
}

pub(crate) enum Replaced {
    Done,
    Changed,
    InTheWay(PathBuf),
}

impl Swap {
    pub(crate) fn begin(folder: &Path, stage: PathBuf) -> std::io::Result<Self> {
        let swap = Self { folder: folder.to_path_buf(), stage, moved: Vec::new() };
        swap.end()?;
        std::fs::create_dir_all(swap.stage.join(HELD))?;
        Ok(swap)
    }

    pub(crate) fn end(&self) -> std::io::Result<()> {
        match std::fs::remove_dir_all(&self.stage) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn held(&self, side: &str, path: &Path) -> PathBuf {
        self.stage.join(HELD).join(side).join(path)
    }

    pub(crate) fn old(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        contents(&self.held("old", path))
    }

    pub(crate) fn replace(&mut self, path: &Path, old: bool, new: bool) -> std::io::Result<Replaced> {
        let here = self.folder.join(path);
        if old {
            match shift(&here, &self.held("old", path)) {
                Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    return Ok(Replaced::Changed);
                }
                shifted => shifted?,
            }
            self.moved.push(Moved { path: path.to_path_buf(), old, new: None });
        }
        if !new {
            prune(&self.folder, path);
            return Ok(Replaced::Done);
        }
        let above = path
            .ancestors()
            .skip(1)
            .filter(|above| std::fs::symlink_metadata(self.folder.join(above)).is_ok_and(|found| !found.is_dir()));
        if let Some(above) = above.last() {
            return Ok(Replaced::InTheWay(above.to_path_buf()));
        }
        let staged = self.stage.join(path);
        if std::fs::symlink_metadata(&staged)?.is_dir() {
            return std::fs::create_dir_all(here).map(|()| Replaced::Done);
        }
        let new = Some(digest(&staged)?);
        match link(&staged, &here) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists && old => return Ok(Replaced::Changed),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                return Ok(Replaced::InTheWay(path.to_path_buf()));
            }
            linked => linked?,
        }
        self.moved.push(Moved { path: path.to_path_buf(), old: false, new });
        Ok(Replaced::Done)
    }

    pub(crate) fn put_back(&self) -> std::io::Result<()> {
        self.moved.iter().rev().map(|moved| self.back(moved)).fold(Ok(()), std::io::Result::and)
    }

    fn back(&self, Moved { path, old, new }: &Moved) -> std::io::Result<()> {
        let here = self.folder.join(path);
        if new.is_some() {
            let taken = self.held("taken", path);
            match shift(&here, &taken) {
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                shifted => shifted?,
            }
            let edited = std::fs::symlink_metadata(&taken).is_ok() && digest(&taken).ok() != *new;
            if edited {
                link(&taken, &here)?;
            } else {
                prune(&self.folder, path);
            }
        }
        if *old {
            match link(&self.held("old", path), &here) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                linked => linked?,
            }
        }
        Ok(())
    }
}

pub(crate) fn contents(file: &Path) -> std::io::Result<Vec<u8>> {
    if file.is_symlink() {
        return std::fs::read_link(file).map(|target| OsString::from(target).into_encoded_bytes());
    }
    std::fs::read(file)
}

fn digest(file: &Path) -> std::io::Result<u64> {
    let mut hasher = DefaultHasher::new();
    hasher.write(&contents(file)?);
    Ok(hasher.finish())
}

pub(crate) fn runs(file: &Path) -> bool {
    std::fs::symlink_metadata(file).is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
}

fn shift(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(above) = to.parent() {
        std::fs::create_dir_all(above)?;
    }
    std::fs::rename(from, to)
}

fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(above) = to.parent() {
        std::fs::create_dir_all(above)?;
    }
    std::fs::hard_link(from, to)
}

fn prune(folder: &Path, path: &Path) {
    let above = path.ancestors().skip(1).take_while(|above| !above.as_os_str().is_empty());
    for above in above {
        if std::fs::remove_dir(folder.join(above)).is_err() {
            break;
        }
    }
}
