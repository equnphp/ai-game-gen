//! 射击工作流的属性、模式和地图工具短词。顺序为英、简中、繁中、日、韩、西、法。
//! 协议键与显示文案分开，保存时仍使用原键，区分大小写。

const WORDS: &[(&str, [&str; 7])] = &[
    (
        "Cover",
        [
            "Cover",
            "掩体",
            "掩體",
            "遮蔽物",
            "엄폐물",
            "Cobertura",
            "Abris",
        ],
    ),
    (
        "Yaw",
        [
            "Yaw",
            "朝向",
            "朝向",
            "向き",
            "방향",
            "Orientación",
            "Orientation",
        ],
    ),
    (
        "Weapon",
        [
            "Weapon",
            "主武器",
            "主武器",
            "メイン武器",
            "주 무기",
            "Arma",
            "Arme",
        ],
    ),
    (
        "Recoil",
        [
            "Recoil",
            "后坐力",
            "後座力",
            "反動",
            "반동",
            "Retroceso",
            "Recul",
        ],
    ),
    (
        "shotAudio",
        [
            "Gunfire sound",
            "枪声",
            "槍聲",
            "銃声",
            "총성",
            "Sonido de disparo",
            "Bruit des tirs",
        ],
    ),
    ("ak47", ["AK-47"; 7]),
    (
        "playerGrenades",
        [
            "Player grenades",
            "我方手榴弹",
            "我方手榴彈",
            "自分の手榴弾",
            "아군 수류탄",
            "Granadas propias",
            "Vos grenades",
        ],
    ),
    (
        "Keep loadout",
        [
            "Keep loadout",
            "保留原装备",
            "保留原裝備",
            "装備を維持",
            "기존 장비 유지",
            "Mantener equipo",
            "Garder l’équipement",
        ],
    ),
    (
        "Verified actor and motion",
        [
            "Verified character and animations",
            "使用已验证的角色和动作资源",
            "使用已驗證的角色和動作資源",
            "検証済みのキャラと動作を使用",
            "검증된 캐릭터와 동작 사용",
            "Personaje y animaciones validados",
            "Personnage et animations validés",
        ],
    ),
    (
        "squad",
        [
            "Squad tactics",
            "小队配合",
            "小隊配合",
            "部隊連携",
            "분대 협동",
            "Tácticas de equipo",
            "Coordination d’équipe",
        ],
    ),
    (
        "enemyGrenades",
        [
            "Enemy grenades",
            "敌方手榴弹",
            "敵方手榴彈",
            "敵の手榴弾",
            "적 수류탄",
            "Granadas enemigas",
            "Grenades ennemies",
        ],
    ),
    (
        "Outfit",
        [
            "Outfit", "服装", "服裝", "衣装", "복장", "Uniforme", "Tenue",
        ],
    ),
    (
        "Plan",
        [
            "Tactics", "战术", "戰術", "戦術", "전술", "Táctica", "Tactique",
        ],
    ),
    (
        "Rounds",
        [
            "Rounds to win",
            "获胜所需局数",
            "獲勝所需局數",
            "必要勝利数",
            "필요 승수",
            "Rondas para ganar",
            "Manches à gagner",
        ],
    ),
    (
        "Time (s)",
        [
            "Fuse (s)",
            "引爆倒计时（秒）",
            "引爆倒數（秒）",
            "爆発まで（秒）",
            "폭발까지(초)",
            "Detonación (s)",
            "Explosion (s)",
        ],
    ),
    (
        "Hit all targets",
        [
            "Hit all targets",
            "命中全部目标后获胜",
            "命中全部目標後獲勝",
            "全標的に命中で勝利",
            "모든 표적 명중 시 승리",
            "Acierta en todos los blancos",
            "Touchez toutes les cibles",
        ],
    ),
    (
        "Keep win rules",
        [
            "Keep win rules",
            "沿用当前胜负条件",
            "沿用目前勝負條件",
            "勝利条件を維持",
            "기존 승리 조건 유지",
            "Mantener condiciones de victoria",
            "Garder les conditions de victoire",
        ],
    ),
    (
        "Current scene and spawn",
        [
            "Keep scene and spawn",
            "沿用当前场景和出生点",
            "沿用目前場景和出生點",
            "シーンと出現位置を維持",
            "기존 장면과 시작 위치 유지",
            "Mantener escena e inicio",
            "Garder la scène et le départ",
        ],
    ),
    // 地图编辑工具。Sites 指爆破模式的安放点。
    (
        "Spawn",
        [
            "Spawn",
            "出生点",
            "出生點",
            "出現位置",
            "시작 위치",
            "Inicio",
            "Départ",
        ],
    ),
    (
        "Target",
        ["Target", "目标", "目標", "標的", "표적", "Blanco", "Cible"],
    ),
    (
        "Remove",
        [
            "Remove", "移除", "移除", "削除", "삭제", "Quitar", "Retirer",
        ],
    ),
    (
        "Width",
        ["Width", "宽度", "寬度", "幅", "너비", "Ancho", "Largeur"],
    ),
    (
        "Depth",
        [
            "Depth",
            "纵深",
            "縱深",
            "奥行き",
            "깊이",
            "Fondo",
            "Profondeur",
        ],
    ),
    (
        "Sites",
        [
            "Bomb sites",
            "爆破点",
            "爆破點",
            "爆弾設置地点",
            "폭탄 설치 지점",
            "Zonas de bomba",
            "Sites de bombe",
        ],
    ),
    (
        "Layout",
        [
            "Layout",
            "布局",
            "配置",
            "配置",
            "배치",
            "Diseño",
            "Disposition",
        ],
    ),
    (
        "Mode",
        ["Mode", "模式", "模式", "モード", "모드", "Modo", "Mode"],
    ),
    (
        "Training",
        [
            "Training",
            "训练",
            "訓練",
            "訓練",
            "훈련",
            "Entrenamiento",
            "Entraînement",
        ],
    ),
    (
        "Combat",
        [
            "Combat", "对战", "對戰", "対戦", "대전", "Combate", "Combat",
        ],
    ),
    (
        "Defuse",
        [
            "Defuse",
            "拆弹",
            "拆彈",
            "爆弾解除",
            "폭탄 해체",
            "Desactivación",
            "Désamorçage",
        ],
    ),
    (
        "Need spawn and two targets",
        [
            "Place a spawn and two targets",
            "请放置一个出生点和两个目标",
            "請放置一個出生點和兩個目標",
            "出現位置と標的2つを配置してください",
            "시작 위치와 표적 2개를 배치하세요",
            "Coloca el inicio y dos blancos",
            "Placez un départ et deux cibles",
        ],
    ),
    (
        "Edit rejected",
        [
            "Edit rejected",
            "修改未通过校验",
            "修改未通過驗證",
            "変更を適用できません",
            "변경을 적용할 수 없습니다",
            "Cambio rechazado",
            "Modification refusée",
        ],
    ),
    (
        "Tap map to place",
        [
            "Tap the map to place",
            "点按地图放置",
            "點按地圖放置",
            "マップをタップして配置",
            "지도를 눌러 배치",
            "Toca el mapa para colocar",
            "Touchez la carte pour placer",
        ],
    ),
    (
        "Undo",
        [
            "Undo",
            "撤销",
            "復原",
            "元に戻す",
            "실행 취소",
            "Deshacer",
            "Annuler",
        ],
    ),
    (
        "Create",
        ["Create", "创建", "建立", "作成", "만들기", "Crear", "Créer"],
    ),
    // 枚举值单独翻译，避免在界面上显示模型返回的内部名称。
    (
        "standard",
        [
            "Standard",
            "标准",
            "標準",
            "標準",
            "표준",
            "Estándar",
            "Standard",
        ],
    ),
    (
        "light",
        ["Light", "轻", "輕", "弱", "약함", "Leve", "Faible"],
    ),
    (
        "strong",
        ["Strong", "强", "強", "強", "강함", "Fuerte", "Fort"],
    ),
    (
        "rush",
        ["Rush", "突击", "突擊", "突撃", "돌격", "Asalto", "Assaut"],
    ),
    (
        "split",
        [
            "Split up",
            "分兵",
            "分兵",
            "分散",
            "분산",
            "Dividirse",
            "Dispersion",
        ],
    ),
    (
        "flank",
        [
            "Flank",
            "包抄",
            "包抄",
            "側面攻撃",
            "측면 공격",
            "Flanqueo",
            "Débordement",
        ],
    ),
    (
        "keep",
        [
            "Keep",
            "保持原样",
            "維持原樣",
            "変更なし",
            "유지",
            "Conservar",
            "Conserver",
        ],
    ),
    (
        "human_urban",
        [
            "Urban uniform",
            "城市作战服",
            "城市作戰服",
            "市街戦服",
            "시가전 전투복",
            "Uniforme urbano",
            "Tenue urbaine",
        ],
    ),
    (
        "human_desert",
        [
            "Desert uniform",
            "沙漠作战服",
            "沙漠作戰服",
            "砂漠戦服",
            "사막 전투복",
            "Uniforme del desierto",
            "Tenue désertique",
        ],
    ),
    (
        "human_woodland",
        [
            "Woodland uniform",
            "丛林作战服",
            "叢林作戰服",
            "森林戦服",
            "삼림 전투복",
            "Uniforme forestal",
            "Tenue forestière",
        ],
    ),
    (
        "range",
        [
            "Shooting range",
            "靶场",
            "靶場",
            "射撃場",
            "사격장",
            "Campo de tiro",
            "Stand de tir",
        ],
    ),
    (
        "combat",
        [
            "Combat", "对战", "對戰", "対戦", "대전", "Combate", "Combat",
        ],
    ),
    (
        "urban",
        ["Urban", "城市", "城市", "市街地", "도심", "Ciudad", "Ville"],
    ),
    (
        "desert",
        [
            "Desert", "沙漠", "沙漠", "砂漠", "사막", "Desierto", "Désert",
        ],
    ),
    (
        "woodland",
        [
            "Woodland", "丛林", "叢林", "森林", "삼림", "Bosque", "Forêt",
        ],
    ),
];

// 与玩法工作流一致，语言索引越界退回英文，未知键返回空串。
pub(super) fn word(i: usize, key: &str) -> &'static str {
    WORDS
        .iter()
        .find(|(id, _)| *id == key)
        .map_or("", |(_, row)| row.get(i).copied().unwrap_or(row[0]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_labels_are_unique_and_complete() {
        let mut seen = std::collections::BTreeSet::new();
        for &(key, row) in WORDS {
            assert!(seen.insert(key), "{key}");
            for (i, label) in row.into_iter().enumerate() {
                assert!(!label.trim().is_empty(), "{key} {i}");
                assert_eq!(word(i, key), label);
            }
        }
        assert_eq!(seen.len(), 49);
    }

    #[test]
    fn locale_order_and_fallback_are_stable() {
        assert_eq!(word(1, "Defuse"), "拆弹");
        assert_eq!(word(2, "Defuse"), "拆彈");
        assert_eq!(word(6, "Create"), "Créer");
        assert_eq!(word(usize::MAX, "Spawn"), "Spawn");
        assert_eq!(word(1, "unknown"), "");
    }
}
