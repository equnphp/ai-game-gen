//! 游戏类别（genre）标签的多语言查找表。
//!
//! 语言索引：0 英语、1 简体中文、2 繁体中文、3 日语、4 韩语、5 西班牙语、6 法语。

/// 支持的语言数量，超出该范围的 locale 统一回落到英语。
const LOCALE_COUNT: usize = 7;

/// 类别标签表：按 id 升序排列（下标 = id - 1），每行依次为 7 种语言的简短通用名。
const LABELS: [[&str; LOCALE_COUNT]; 19] = [
    // 1 生活模拟
    ["Life Sim", "生活模拟", "生活模擬", "生活シミュレーション", "생활 시뮬레이션", "Simulación de vida", "Simulation de vie"],
    // 2 物理探索
    ["Physics Exploration", "物理探索", "物理探索", "物理探索", "물리 탐험", "Exploración física", "Exploration physique"],
    // 3 城市驾驶
    ["City Driving", "城市驾驶", "城市駕駛", "都市ドライブ", "도시 운전", "Conducción urbana", "Conduite urbaine"],
    // 4 动作平台
    ["Action Platformer", "动作平台", "動作平台", "アクションプラットフォーム", "액션 플랫포머", "Plataformas de acción", "Plateforme d'action"],
    // 5 跳跃闯关
    ["Jumping Challenge", "跳跃闯关", "跳躍闖關", "ジャンプアクション", "점프 액션", "Desafío de saltos", "Défi de saut"],
    // 6 射击对战
    ["Shooter Battle", "射击对战", "射擊對戰", "シューティングバトル", "슈팅 대전", "Combate de disparos", "Combat de tir"],
    // 7 剧情射击
    ["Story Shooter", "剧情射击", "劇情射擊", "ストーリーシューター", "스토리 슈터", "Shooter de historia", "Shooter narratif"],
    // 8 队伍冒险
    ["Team Adventure", "队伍冒险", "隊伍冒險", "チームアドベンチャー", "팀 어드벤처", "Aventura en equipo", "Aventure d'équipe"],
    // 9 生存探索
    ["Survival Exploration", "生存探索", "生存探索", "サバイバル探索", "생존 탐험", "Exploración de supervivencia", "Exploration de survie"],
    // 10 双人合作
    ["Two-Player Co-op", "双人合作", "雙人合作", "二人協力プレイ", "2인 협동", "Cooperativo para dos", "Coopération à deux"],
    // 11 即时冒险
    ["Real-time Adventure", "即时冒险", "即時冒險", "リアルタイムアドベンチャー", "실시간 어드벤처", "Aventura en tiempo real", "Aventure en temps réel"],
    // 12 战棋
    ["Tactics", "战棋", "戰棋", "タクティクス", "전술 시뮬레이션", "Táctica", "Tactique"],
    // 13 篮球
    ["Basketball", "篮球", "籃球", "バスケ", "농구", "Baloncesto", "Basket"],
    // 14 足球
    ["Soccer", "足球", "足球", "サッカー", "축구", "Fútbol", "Football"],
    // 15 能力探索
    ["Ability Exploration", "能力探索", "能力探索", "能力探索", "능력 탐험", "Exploración de habilidades", "Exploration d'aptitudes"],
    // 16 日历社交
    ["Calendar Social", "日历社交", "日曆社交", "カレンダーソーシャル", "캘린더 소셜", "Social de calendario", "Social de calendrier"],
    // 17 剧情战术
    ["Story Tactics", "剧情战术", "劇情戰術", "ストーリータクティクス", "스토리 전술", "Táctica narrativa", "Tactique narrative"],
    // 18 格斗
    ["Fighting", "格斗", "格鬥", "格闘", "격투", "Lucha", "Combat"],
    // 19 道具赛车
    ["Item Racing", "道具赛车", "道具賽車", "アイテムレース", "아이템 레이싱", "Carreras con objetos", "Course à objets"],
];

/// 按 id 与语言返回类别名称。
///
/// - `id` 不在 1..=19 时返回空字符串；
/// - `locale` 超出已知范围时回落到英语。
pub fn label(id: u8, locale: usize) -> &'static str {
    if !(1..=19).contains(&id) {
        return "";
    }
    let lang = if locale < LOCALE_COUNT { locale } else { 0 };
    LABELS[(id - 1) as usize][lang]
}

#[cfg(test)]
mod tests {
    use super::label;

    // 合法 id 与语言应返回对应译名，且全部组合均非空
    #[test]
    fn returns_label_for_valid_id_and_locale() {
        assert_eq!(label(1, 0), "Life Sim");
        assert_eq!(label(1, 1), "生活模拟");
        assert_eq!(label(1, 2), "生活模擬");
        assert_eq!(label(12, 3), "タクティクス");
        assert_eq!(label(14, 5), "Fútbol");
        assert_eq!(label(19, 6), "Course à objets");
        for id in 1..=19u8 {
            for locale in 0..7usize {
                assert!(!label(id, locale).is_empty());
            }
        }
    }

    // 非法 id 返回空串，未知语言回落到英语
    #[test]
    fn handles_invalid_id_and_unknown_locale() {
        assert_eq!(label(0, 0), "");
        assert_eq!(label(20, 1), "");
        assert_eq!(label(255, 6), "");
        assert_eq!(label(13, 7), "Basketball");
        assert_eq!(label(18, usize::MAX), "Fighting");
    }
}
