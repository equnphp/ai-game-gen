//! 原始文本仅生成有界数据。固定能力模板负责 ID、引用、数值单位和行为，模型不能注入脚本。
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
pub const TASK: &str = include_str!("adventure_task.txt");
pub fn requested(text: &str) -> bool {
    ["RPG:", "RPG：", "rpg:", "rpg：", "冒险:", "冒险："]
        .iter()
        .any(|p| {
            text.strip_prefix(p)
                .is_some_and(|rest| !rest.trim().is_empty())
        })
}
pub fn schema_hash() -> String {
    digest(&format!("gg-adventure-recipe/1\n{TASK}"))
}
pub fn grant_hash(text: &str) -> String {
    digest(&format!("{}\n{}", schema_hash(), digest(text)))
}
fn digest(text: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub title: String,
    pub regions: Vec<String>,
    pub hp: u32,
    pub enemy_hp: u32,
    pub damage: u32,
    pub poison: u32,
    pub stacks: u8,
    pub speed: u32,
    pub cooldown: u16,
    pub aggro: u32,
    pub enemy_damage: u32,
    pub xp: u32,
    pub level_xp: u32,
    pub bonus: u32,
    pub unlock: u32,
}
impl Default for Recipe {
    fn default() -> Self {
        Self {
            title: "Sunreach".into(),
            regions: vec!["Vale".into(), "Crags".into(), "Summit".into()],
            hp: 160,
            enemy_hp: 32,
            damage: 18,
            poison: 3,
            stacks: 2,
            speed: 12000,
            cooldown: 35,
            aggro: 3300,
            enemy_damage: 5,
            xp: 20,
            level_xp: 20,
            bonus: 4,
            unlock: 2,
        }
    }
}
const BAD: &str = "RPG_RECIPE_INVALID";
fn name(v: &str) -> bool {
    !v.is_empty()
        && v.trim() == v
        && v.chars().count() <= 32
        && v.chars().all(|c| {
            c.is_alphanumeric()
                || matches!(c, ' ' | '-' | '_' | '·' | 'ー' | '\'' | '’')
                || ('\u{0e00}'..='\u{0e7f}').contains(&c)
        })
}
impl Recipe {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        if text.len() > 4096 {
            return Err(BAD);
        }
        let v: Self = serde_json::from_str(text).map_err(|_| BAD)?;
        v.validate()?;
        Ok(v)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if !name(&self.title)
            || !(2..=4).contains(&self.regions.len())
            || self.regions.iter().enumerate().any(|(i, n)| {
                !name(n)
                    || self.regions[..i]
                        .iter()
                        .any(|v| v.to_lowercase() == n.to_lowercase())
            })
            || !(80..=300).contains(&self.hp)
            || !(12..=90).contains(&self.enemy_hp)
            || !(8..=48).contains(&self.damage)
            || !(1..=6).contains(&self.poison)
            || !(1..=3).contains(&self.stacks)
            || !(6000..=18000).contains(&self.speed)
            || !(20..=100).contains(&self.cooldown)
            || !(2500..=7000).contains(&self.aggro)
            || !(2..=14).contains(&self.enemy_damage)
            || !(8..=50).contains(&self.xp)
            || !(1..=self.xp).contains(&self.level_xp)
            || !(1..=10).contains(&self.bonus)
            || !(2..=3).contains(&self.unlock)
        {
            return Err(BAD);
        }
        Ok(())
    }
    // 分组采用支持在不覆盖手改数据的情况下只替换敌人或某一类数值。
    pub fn merge(&mut self, r: &Self, i: usize) {
        match i {
            0 => {
                self.title = r.title.clone();
                self.regions = r.regions.clone()
            }
            1 => {
                self.damage = r.damage;
                self.unlock = r.unlock
            }
            2 => {
                self.poison = r.poison;
                self.stacks = r.stacks
            }
            3 => {
                self.speed = r.speed;
                self.cooldown = r.cooldown
            }
            4 => {
                self.aggro = r.aggro;
                self.enemy_damage = r.enemy_damage;
                self.enemy_hp = r.enemy_hp
            }
            5 => {
                self.hp = r.hp;
                self.xp = r.xp;
                self.level_xp = r.level_xp;
                self.bonus = r.bonus
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_proposal() {
        let mut r = Recipe::default();
        let raw = serde_json::to_string(&r).unwrap();
        assert_eq!(Recipe::parse(&raw), Ok(r.clone()));
        for bad in [
            raw.replace("{", "{\"hp\":120,"),
            raw.replace("{", "{\"code\":0,"),
            format!("~~~{raw}~~~"),
            raw.replace("160", "0"),
            raw.replace("Vale", "Crags"),
        ] {
            assert!(Recipe::parse(&bad).is_err());
        }
        let mut edited = r.clone();
        edited.damage = 39;
        r.enemy_hp = 81;
        edited.merge(&r, 4);
        assert_eq!((edited.damage, edited.enemy_hp), (39, 81));
    }
}
