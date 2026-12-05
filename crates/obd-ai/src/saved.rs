//! Encrypted copies of the items the owner explicitly kept in local history.
//! The scanner writes these copies only after consent. The MCP process has
//! read-only access to this index and never opens the original history.

use std::path::Path;

use obd_core::session::Session;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::debug::read::DebugCapture;
use crate::store::{
    Store, new_id, present, remove_directory, remove_if_present, valid_id, write_atomic,
};
use crate::{Error, Result};

const INDEX: &str = "historico.bin";
const FOLDER: &str = "salvos";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Recording,
    Report,
    Debug,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalItem {
    pub local_id: String,
    pub kind: Kind,
    pub revision: u64,
    pub started_at_unix_ms: u64,
    pub duration_ms: u64,
    #[serde(default)]
    pub frames: usize,
    pub profile_name: String,
    pub vin: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Item {
    pub id: String,
    #[serde(flatten)]
    pub local: LocalItem,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Content {
    Recording(Session),
    Report(Value),
    Debug(DebugCapture),
}

impl Content {
    fn kind(&self) -> Kind {
        match self {
            Self::Recording(_) => Kind::Recording,
            Self::Report(_) => Kind::Report,
            Self::Debug(_) => Kind::Debug,
        }
    }
}

fn read<T: DeserializeOwned>(store: &Store, path: &Path, name: &str) -> Result<T> {
    let sealed = std::fs::read(path)?;
    let plain = store.key.open(name, &sealed)?;
    Ok(serde_json::from_slice(&plain)?)
}

fn write<T: Serialize>(store: &Store, path: &Path, name: &str, value: &T) -> Result<()> {
    let plain = zeroize::Zeroizing::new(serde_json::to_vec(value)?);
    write_atomic(path, &store.key.seal(name, &plain)?)
}

pub(crate) fn list(store: &Store) -> Result<Vec<Item>> {
    match read(store, &store.dir.join(INDEX), INDEX) {
        Err(Error::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        result => result,
    }
}

/// How many saved items are kept; `None` when their list cannot be read.
pub fn count(store: &Store) -> Option<usize> {
    list(store).ok().map(|items| items.len())
}

pub(crate) fn load(store: &Store, item: &Item) -> Result<Content> {
    if !valid_id(&item.id) {
        return Err(Error::Damaged);
    }
    let name = format!("{}.bin", item.id);
    let content: Content = read(store, &store.dir.join(FOLDER).join(&name), &name)?;
    if content.kind() != item.local.kind {
        return Err(Error::Damaged);
    }
    Ok(content)
}

/// Serialized and encrypted payload prepared without holding the store lock.
pub struct Prepared {
    pub local: LocalItem,
    id: String,
    sealed: Vec<u8>,
}

/// Serializes and seals `content` for `local` when its revision is newer than
/// what is already in the store. Safe to run outside `Store::lock`.
pub fn prepare(store: &Store, local: LocalItem, content: Content) -> Result<Option<Prepared>> {
    if local.kind != content.kind()
        || matches!(&content, Content::Recording(session) if session.is_demo())
    {
        return Err(Error::NotFound);
    }
    let items = list(store)?;
    let existing = items
        .iter()
        .find(|item| item.local.local_id == local.local_id && item.local.kind == local.kind);
    let id = match existing {
        Some(item) if item.local.revision >= local.revision => return Ok(None),
        Some(item) => item.id.clone(),
        None => new_id()?,
    };
    if !valid_id(&id) {
        return Err(Error::Damaged);
    }
    let name = format!("{id}.bin");
    let plain = zeroize::Zeroizing::new(serde_json::to_vec(&content)?);
    let sealed = store.key.seal(&name, &plain)?;
    Ok(Some(Prepared { local, id, sealed }))
}

/// Atomically writes prepared items and updates the encrypted index.
/// Call with `Store::lock` held.
pub fn commit_all(store: &Store, prepared: Vec<Prepared>) -> Result<()> {
    if prepared.is_empty() {
        return Ok(());
    }
    let mut items = list(store)?;
    let dir = store.dir.join(FOLDER);
    std::fs::create_dir_all(&dir)?;
    let mut changed = false;
    let mut obsolete = Vec::new();
    for p in prepared {
        if !valid_id(&p.id) {
            return Err(Error::Damaged);
        }
        let existing = items.iter_mut().find(|item| {
            item.local.local_id == p.local.local_id && item.local.kind == p.local.kind
        });
        match existing {
            Some(item) if item.local.revision >= p.local.revision => continue,
            Some(item) => {
                if item.id != p.id {
                    obsolete.push(std::mem::replace(&mut item.id, p.id.clone()));
                }
                item.local = p.local;
            }
            None => items.push(Item {
                id: p.id.clone(),
                local: p.local,
            }),
        }
        let name = format!("{}.bin", p.id);
        write_atomic(&dir.join(&name), &p.sealed)?;
        changed = true;
    }
    if changed {
        write(store, &store.dir.join(INDEX), INDEX, &items)?;
        for old_id in obsolete {
            let _ = remove_if_present(&dir.join(format!("{old_id}.bin")));
        }
    }
    Ok(())
}

/// A late diagnostic revision replaces its own copy and no other item.
/// A saved item is never rotated out of this archive.
pub fn keep(store: &Store, local: LocalItem, content: Content) -> Result<()> {
    if let Some(prepared) = prepare(store, local, content)? {
        commit_all(store, vec![prepared])?;
    }
    Ok(())
}

pub fn has_revision(store: &Store, local: &LocalItem) -> Result<bool> {
    Ok(list(store)?.iter().any(|item| {
        item.local.local_id == local.local_id
            && item.local.kind == local.kind
            && item.local.revision >= local.revision
    }))
}

/// Refreshes the profile label in the encrypted index without rewriting samples.
pub fn rename_profile(store: &Store, ids: &[String], name: &str) -> Result<()> {
    let ids: std::collections::HashSet<_> = ids.iter().collect();
    let mut items = list(store)?;
    let mut changed = false;
    for item in &mut items {
        if ids.contains(&item.local.local_id) && item.local.profile_name != name {
            item.local.profile_name = name.to_owned();
            changed = true;
        }
    }
    if changed {
        write(store, &store.dir.join(INDEX), INDEX, &items)?;
    }
    Ok(())
}

/// Withdraw a saved item by its internal history identifier.
pub fn remove_local(store: &Store, local_id: &str) -> Result<()> {
    let mut items = list(store)?;
    let Some(index) = items
        .iter()
        .position(|item| item.local.local_id == local_id)
    else {
        return Ok(());
    };
    let item = items.remove(index);
    if !valid_id(&item.id) {
        return Err(Error::Damaged);
    }
    write(store, &store.dir.join(INDEX), INDEX, &items)?;
    let path = store.dir.join(FOLDER).join(format!("{}.bin", item.id));
    if let Err(err) = std::fs::remove_file(path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        return Err(err.into());
    }
    Ok(())
}

pub(crate) fn reset(dir: &Path) -> Result<()> {
    let index = dir.join(INDEX);
    let staged = remove_if_present(&index.with_extension("tmp"));
    let index = remove_if_present(&index);
    let contents = remove_directory(&dir.join(FOLDER));
    index.and(contents).and(staged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::SystemProtector;
    use crate::store::tests::{folder, session};

    #[test]
    fn renaming_an_item_changes_only_its_encrypted_metadata() {
        let dir = folder("rename-saved");
        let store = Store::open(&dir, &SystemProtector).unwrap();
        let item = LocalItem {
            local_id: "one".into(),
            kind: Kind::Recording,
            revision: 1,
            started_at_unix_ms: 1,
            duration_ms: 0,
            frames: 0,
            profile_name: "Old".into(),
            vin: None,
        };
        let sample = session(1, "9BWZZZ377VT004251");
        keep(&store, item.clone(), Content::Recording(sample.clone())).unwrap();
        keep(
            &store,
            LocalItem {
                local_id: "two".into(),
                ..item.clone()
            },
            Content::Recording(sample),
        )
        .unwrap();
        let items = list(&store).unwrap();
        let path = dir.join(FOLDER).join(format!("{}.bin", items[0].id));
        let bytes = std::fs::read(&path).unwrap();
        rename_profile(&store, &["one".into()], "New").unwrap();
        let items = list(&store).unwrap();
        assert_eq!(items[0].local.profile_name, "New");
        assert_eq!(items[1].local.profile_name, "Old");
        assert!(has_revision(&store, &item).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn prepare_and_commit_all_skip_stale_revisions_and_clean_replaced_ids() {
        let dir = folder("prepare-commit");
        let store = Store::open(&dir, &SystemProtector).unwrap();
        let sample = session(1, "9BWZZZ377VT004251");
        let mut item = LocalItem {
            local_id: "rec-1".into(),
            kind: Kind::Recording,
            revision: 1,
            started_at_unix_ms: 1,
            duration_ms: 0,
            frames: 10,
            profile_name: "Car".into(),
            vin: None,
        };
        let p_first = prepare(&store, item.clone(), Content::Recording(sample.clone()))
            .unwrap()
            .unwrap();
        let p_other = prepare(&store, item.clone(), Content::Recording(sample.clone()))
            .unwrap()
            .unwrap();
        commit_all(&store, vec![p_first]).unwrap();
        assert!(prepare(&store, item.clone(), Content::Recording(sample.clone())).unwrap().is_none());
        // Committing a stale revision is a no-op.
        commit_all(&store, vec![p_other]).unwrap();
        let old_id = list(&store).unwrap()[0].id.clone();

        item.revision = 2;
        let p_rev2 = prepare(&store, item.clone(), Content::Recording(sample))
            .unwrap()
            .unwrap();
        commit_all(&store, vec![p_rev2]).unwrap();
        let items = list(&store).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].local.revision, 2);
        assert_eq!(items[0].id, old_id);
        let Content::Recording(loaded) = load(&store, &items[0]).unwrap() else {
            panic!("expected recording");
        };
        assert_eq!(loaded.frames.len(), 10);
    }
}

pub(crate) fn has_reset_artifacts(dir: &Path) -> bool {
    let index = dir.join(INDEX);
    present(&index) || present(&index.with_extension("tmp")) || present(&dir.join(FOLDER))
}
