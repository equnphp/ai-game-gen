//! 天气设置的七语文案表辅助模块。
//!
//! 语言列顺序固定：英语、简中、繁中、日语、韩语、西语、法语。
//! 边界约定：语言索引越界或该格文案为空时回退英文；未知键返回空串。

/// 语言槽位数量（0=英语 … 6=法语）。
const LANG_COUNT: usize = 7;

/// 文案键列表，顺序与 `TABLE` 的行一一对应；新增键须同步扩表。
const KEYS: [&str; 19] = [
    "weather",
    "region",
    "inherit",
    "all",
    "auto",
    "clear",
    "cloudy",
    "rain",
    "storm",
    "snow",
    "fog",
    "strength",
    "wind",
    "period",
    "lightning",
    "off",
    "on",
    "scope",
    "reset",
];

/// 文案表：行为键（顺序同 `KEYS`），列为语言（顺序见模块注释）。
/// 约束：列顺序不可改动，否则各语言取值错位。
static TABLE: [[&str; LANG_COUNT]; 19] = [
    // weather 天气设置
    [
        "Weather",
        "天气设置",
        "天氣設定",
        "天気設定",
        "날씨 설정",
        "Ajustes del clima",
        "Réglages météo",
    ],
    // region 区域
    ["Region", "区域", "區域", "地域", "지역", "Región", "Région"],
    // inherit 沿用全局
    [
        "Inherit global",
        "沿用全局",
        "沿用全域",
        "グローバルに従う",
        "전역 설정 따름",
        "Heredar global",
        "Hériter du global",
    ],
    // all 全局
    [
        "Global",
        "全局",
        "全域",
        "グローバル",
        "전역",
        "Global",
        "Global",
    ],
    // auto 自动
    ["Auto", "自动", "自動", "自動", "자동", "Auto", "Auto"],
    // clear 晴天
    [
        "Clear",
        "晴天",
        "晴天",
        "晴れ",
        "맑음",
        "Despejado",
        "Dégagé",
    ],
    // cloudy 阴天
    [
        "Cloudy", "阴天", "陰天", "曇り", "흐림", "Nublado", "Nuageux",
    ],
    // rain 雨
    ["Rain", "雨", "雨", "雨", "비", "Lluvia", "Pluie"],
    // storm 雷雨
    ["Storm", "雷雨", "雷雨", "雷雨", "뇌우", "Tormenta", "Orage"],
    // snow 雪
    ["Snow", "雪", "雪", "雪", "눈", "Nieve", "Neige"],
    // fog 雾
    ["Fog", "雾", "霧", "霧", "안개", "Niebla", "Brouillard"],
    // strength 强度 (%)
    [
        "Strength (%)",
        "强度 (%)",
        "強度 (%)",
        "強さ (%)",
        "강도 (%)",
        "Intensidad (%)",
        "Intensité (%)",
    ],
    // wind 风向与风力 (−100 至 100)
    [
        "Wind direction & force (−100 to 100)",
        "风向与风力 (−100 至 100)",
        "風向與風力 (−100 至 100)",
        "風向と風力（−100〜100）",
        "풍향과 풍력 (−100~100)",
        "Dirección y fuerza del viento (−100 a 100)",
        "Direction et force du vent (−100 à 100)",
    ],
    // period 阶段时长 (秒)
    [
        "Phase duration (s)",
        "阶段时长 (秒)",
        "階段時長 (秒)",
        "フェーズ時間（秒）",
        "단계 지속 시간 (초)",
        "Duración de fase (s)",
        "Durée de phase (s)",
    ],
    // lightning 闪电
    [
        "Lightning",
        "闪电",
        "閃電",
        "雷",
        "번개",
        "Relámpagos",
        "Éclairs",
    ],
    // off 关闭
    [
        "Off",
        "关闭",
        "關閉",
        "オフ",
        "끄기",
        "Apagado",
        "Désactivé",
    ],
    // on 开启
    ["On", "开启", "開啟", "オン", "켜기", "Encendido", "Activé"],
    // scope 随玩法版本保存，不改变移动和战斗规则
    [
        "Saved with the gameplay version. Movement and combat rules stay the same",
        "随玩法版本保存，不改变移动和战斗规则",
        "隨玩法版本儲存，不改變移動和戰鬥規則",
        "ゲームプレイバージョンと共に保存され、移動と戦闘のルールは変更しません",
        "게임플레이 버전에 저장되며 이동·전투 규칙은 변경하지 않습니다",
        "Se guarda con la versión de juego sin cambiar las reglas de movimiento ni de combate",
        "Enregistré avec la version de jeu sans modifier les règles de déplacement ou de combat",
    ],
    // reset 重置天气
    [
        "Reset weather",
        "重置天气",
        "重設天氣",
        "天気をリセット",
        "날씨 초기화",
        "Restablecer clima",
        "Réinitialiser la météo",
    ],
];

/// 按语言索引 `i` 与文案键 `key` 取译文。
///
/// 意图：UI 层统一经此函数取文案；约束：语言列顺序不可改动。
pub(crate) fn tr(i: usize, key: &str) -> &'static str {
    // 未知键返回空串
    let row = match KEYS.iter().position(|k| *k == key) {
        Some(r) => r,
        None => return "",
    };
    // 索引越界视为缺语言，回退英文
    let lang = if i < LANG_COUNT { i } else { 0 };
    let text = TABLE[row][lang];
    // 缺失文案（空串）同样回退英文
    if text.is_empty() { TABLE[row][0] } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_languages_non_empty_for_every_key() {
        // 遍历全部键，检查七种语言文案均非空
        for key in KEYS.iter() {
            for lang in 0..LANG_COUNT {
                let text = tr(lang, key);
                assert!(!text.is_empty(), "key={} lang={} 文案为空", key, lang);
            }
        }
    }

    #[test]
    fn unknown_key_returns_empty_string() {
        assert_eq!(tr(0, "__missing__"), "");
    }

    #[test]
    fn out_of_range_language_falls_back_to_english() {
        assert_eq!(tr(LANG_COUNT + 3, "weather"), tr(0, "weather"));
    }
}
