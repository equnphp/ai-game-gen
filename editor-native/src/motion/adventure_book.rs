//! 每个工程分支拥有独立的玩法版本簿。模型只写候选，提交时重新核对所见版本。
use super::{AdventureWorld, recipe::Recipe, slot_store::SlotStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
const BAD: &str = "ADVENTURE_BOOK_INVALID";
const STALE: &str = "ADVENTURE_BOOK_CHANGED";
const FORMAT: &str = "gg-adventure-book/1";
fn sha(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edition {
    pub revision: u64,
    pub recipe: Recipe,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<super::Atlas>,
    pub snapshot: String,
    pub proposal: Option<uuid::Uuid>,
    pub groups: [bool; 6],
    pub parent: u64,
    // 老版本缺字段时保持原序列化字节，避免切换旧版本时失去角色进度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather: Option<crate::weather_profile::Profile>,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Book {
    format: String,
    key: String,
    pub versions: Vec<Edition>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seal {
    data: String,
    digest: String,
}
impl Book {
    fn read(store: &SlotStore, key: &str) -> Result<Self, &'static str> {
        let mut best = None;
        let mut present = false;
        for parity in 0..=1 {
            let Some(bytes) = store.read(parity)? else {
                continue;
            };
            present = true;
            let Ok(env) = serde_json::from_slice::<Seal>(&bytes) else {
                continue;
            };
            if sha(env.data.as_bytes()) != env.digest {
                continue;
            }
            let Ok(book) = serde_json::from_str::<Book>(&env.data) else {
                continue;
            };
            if book.format != FORMAT || book.key != key {
                return Err(BAD);
            }
            if book.versions.is_empty()
                || book.versions.len() % 2 != parity
                || book.versions.iter().enumerate().any(|(i, v)| {
                    v.revision != i as u64 + 1
                        || v.parent >= v.revision
                        || v.snapshot.is_empty()
                        || v.recipe.validate().is_err()
                        || v.weather.is_some_and(|p| !p.valid(v.recipe.regions.len()))
                })
            {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|old: &Book| book.versions.len() > old.versions.len())
            {
                best = Some(book)
            }
        }
        match best {
            Some(b) => Ok(b),
            None if !present => Ok(Self {
                format: FORMAT.into(),
                key: key.into(),
                versions: vec![],
            }),
            _ => Err(BAD),
        }
    }
    pub fn open(root: &Path, project: &str, branch: &str) -> Result<Self, &'static str> {
        if project.is_empty() || branch.is_empty() {
            return Err(BAD);
        }
        let key = sha(&serde_json::to_vec(&(FORMAT, project, branch)).map_err(|_| BAD)?);
        Self::read(&SlotStore::open(root, &key)?, &key)
    }
    pub fn identity(&self, ver: &Edition) -> Result<String, &'static str> {
        Ok(sha(&serde_json::to_vec(&(&self.key, ver)).map_err(|_| BAD)?))
    }
    pub fn append(&mut self, root: &Path, ver: Edition) -> Result<(), &'static str> {
        ver.recipe.validate()?;
        if ver
            .weather
            .is_some_and(|p| !p.valid(ver.recipe.regions.len()))
        {
            return Err(BAD);
        }
        if ver.snapshot.is_empty()
            || ver.revision != self.versions.len() as u64 + 1
            || ver.parent >= ver.revision
        {
            return Err(STALE);
        }
        let identity = self.identity(&ver)?;
        AdventureWorld::open_on(None, &identity, &ver.recipe, ver.terrain.as_ref())?;
        let store = SlotStore::open(root, &self.key)?;
        let mut next = Self::read(&store, &self.key)?;
        if next.versions != self.versions {
            return Err(STALE);
        }
        next.versions.push(ver);
        let data = serde_json::to_string(&next).map_err(|_| BAD)?;
        let bytes = serde_json::to_vec(&Seal {
            digest: sha(data.as_bytes()),
            data,
        })
        .map_err(|_| BAD)?;
        store.replace(next.versions.len() % 2, &bytes)?;
        let check = Self::read(&store, &self.key)?;
        if check.versions != next.versions {
            return Err(BAD);
        }
        *self = check;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weather_keeps_previous_identity_and_resumes_from_saved_tick() {
        use crate::weather_profile::{Profile, seed};
        let root = crate::motion_snapshot::resume_tests::TempRoot::new();
        let open = || Book::open(&root.0, "weather", "main").unwrap();
        let mut book = open();
        let old = Edition {
            revision: 1,
            terrain: None,
            parent: 0,
            recipe: Recipe::default(),
            snapshot: "s".into(),
            proposal: None,
            groups: [false; 6],
            weather: None,
        };
        let original = book.identity(&old).unwrap();
        assert!(!serde_json::to_string(&old).unwrap().contains("weather"));
        book.append(&root.0, old.clone()).unwrap();
        let mut config = Profile::default();
        config.global.mode = 3;
        config.zones[1] = Some(crate::weather::Settings {
            mode: 5,
            ..Default::default()
        });
        let version = Edition {
            revision: 2,
            parent: 1,
            weather: Some(config),
            ..old.clone()
        };
        let id = book.identity(&version).unwrap();
        assert_ne!(
            book.identity(&Edition {
                weather: None,
                ..version.clone()
            })
            .unwrap(),
            id
        );
        book.append(&root.0, version.clone()).unwrap();
        let mut game = AdventureWorld::open(Some(&root.0), &id, &version.recipe).unwrap();
        for _ in 0..21 {
            game.step(&[]).unwrap();
        }
        let tick = game.frame().movement.tick;
        let key = seed(&version.recipe.title);
        let rain = config.sample(0, tick, key);
        game.checkpoint(None).unwrap();
        drop(game);
        let read = open();
        assert_eq!(read.identity(&read.versions[0]).unwrap(), original);
        let v = &read.versions[1];
        let cfg = v.weather.unwrap();
        assert!(cfg.sample(1, tick, key).snow > 0.);
        let mut resumed =
            AdventureWorld::open(Some(&root.0), &read.identity(v).unwrap(), &v.recipe).unwrap();
        assert!(resumed.step(&[]).is_err());
        assert_eq!(resumed.frame().movement.tick, tick);
        assert_eq!(
            cfg.sample(resumed.active(), resumed.frame().movement.tick, key),
            rain
        );
        let mut invalid = cfg;
        invalid.zones[3] = Some(Default::default());
        assert!(
            book.append(
                &root.0,
                Edition {
                    revision: 3,
                    weather: Some(invalid),
                    ..version
                }
            )
            .is_err()
        );
        assert_eq!(open().versions.len(), 2);
    }
    #[test]
    fn projects_and_concurrent_edit() {
        let root = crate::motion_snapshot::resume_tests::TempRoot::new();
        let open = || Book::open(&root.0, "a", "blue").unwrap();
        let mut a = open();
        let mut stale = open();
        let ver = Edition {
            revision: 1,
            terrain: None,
            weather: None,
            parent: 0,
            recipe: Recipe::default(),
            snapshot: "s".into(),
            proposal: None,
            groups: [false; 6],
        };
        a.append(&root.0, ver.clone()).unwrap();
        assert_eq!(stale.append(&root.0, ver.clone()), Err(STALE));
        assert!(open().versions == vec![ver]);
        assert!(
            Book::open(&root.0, "a", "green")
                .unwrap()
                .versions
                .is_empty()
        );
        assert!(
            Book::open(&root.0, "b", "blue")
                .unwrap()
                .versions
                .is_empty()
        );
    }
}
