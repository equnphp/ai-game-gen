//! 游戏内页面组件的短文案：英语、简中、繁中、日语、韩语、西班牙语、法语。
//! 语言顺序与 hud_copy 一致，键集独立登记，不与 hud_copy 互相兜底。
//! 只提供静态词表，不判断组件是否存在、图片是否有效或菜单是否已配置。

// 每行依次为英、简中、繁中、日、韩、西、法；键顺序即需求清单顺序，禁止重复登记。
// badPng 中的 2 MB 与 1024 × 1024 只是提示文案，真实上限由调用方校验，这里不解析数值。
const WORDS: &[(&str, [&str; 7])] = &[
    ("widgetImage", ["Image","图片","圖片","画像","이미지","Imagen","Image"]),
    ("widgetList", ["List","列表","列表","リスト","목록","Lista","Liste"]),
    ("widgetMap", ["Minimap","小地图","小地圖","ミニマップ","미니맵","Minimapa","Mini-carte"]),
    ("widgetRoster", ["Team","队伍","隊伍","チーム","팀","Equipo","Équipe"]),
    ("widgetGauge", ["Gauge","环形仪表","環形儀表","リングゲージ","링 게이지","Medidor","Jauge"]),
    ("widgetCompass", ["Compass","指南针","指南針","コンパス","나침반","Brújula","Boussole"]),
    ("widgetSteps", ["Level route","关卡路线","關卡路線","ステージ経路","스테이지 경로","Ruta de niveles","Parcours des niveaux"]),
    ("widgetStats", ["Stats","属性","屬性","ステータス","능력치","Atributos","Statistiques"]),
    ("fitContain", ["Fit","等比适应","等比適應","比率を維持","비율 유지","Ajustar","Ajuster"]),
    ("fitCover", ["Fill","裁切填充","裁切填滿","切り抜きで埋める","잘라 채우기","Rellenar","Remplir"]),
    ("fitStretch", ["Stretch","拉伸","拉伸","引き伸ばし","늘리기","Estirar","Étirer"]),
    ("fitNine", ["9-slice","九宫格","九宮格","9スライス","9슬라이스","9 cortes","9 tranches"]),
    ("sliceBorder", ["9-slice margins","九宫格边距","九宮格邊距","9スライスの余白","9슬라이스 여백","Márgenes 9 cortes","Marges 9 tranches"]),
    ("pickPng", ["Choose PNG","选择 PNG","選擇 PNG","PNGを選択","PNG 선택","Elegir PNG","Choisir un PNG"]),
    ("dropPng", ["Drop PNG","拖入 PNG","拖入 PNG","PNGをドロップ","PNG 끌어다 놓기","Soltar PNG","Déposer un PNG"]),
    ("badPng", ["Use one valid PNG (max 2 MB and 1024 × 1024)","请使用单张有效 PNG（不超过 2 MB 和 1024 × 1024）","請使用單張有效 PNG（不超過 2 MB 和 1024 × 1024）","有効な PNG を1枚使用してください（2 MB・1024 × 1024 以内）","유효한 PNG 1개를 사용하세요 (2 MB, 1024 × 1024 이하)","Usa un PNG válido (máx. 2 MB y 1024 × 1024)","Utilisez un PNG valide (2 Mo et 1024 × 1024 max)"]),
    ("missingPng", ["Image unavailable","图片不可用","圖片不可用","画像を利用できません","이미지를 사용할 수 없음","Imagen no disponible","Image indisponible"]),
    ("skin", ["Artwork","图片素材","圖片素材","画像素材","이미지 소재","Gráficos","Illustrations"]),
    ("frameSkin", ["Frame","边框","邊框","フレーム","테두리","Marco","Cadre"]),
    ("badgeSkin", ["Badge","徽章","徽章","バッジ","뱃지","Insignia","Insigne"]),
    ("starSkin", ["Star","星标","星標","スター","별","Estrella","Étoile"]),
    ("heartSkin", ["Health","生命","生命","体力","체력","Salud","Vie"]),
    ("source", ["Data source","数据来源","資料來源","データソース","데이터 소스","Fuente de datos","Source de données"]),
    ("listFields", ["HUD readouts","界面读数","介面讀數","画面の読み取り値","화면 표시값","Lecturas del HUD","Lectures de l’ATH"]),
    ("listChapters", ["Level list","关卡目录","關卡目錄","ステージ一覧","스테이지 목록","Lista de niveles","Liste des niveaux"]),
    ("listBag", ["Inventory items","背包物品","背包物品","持ち物","가방 아이템","Objetos de la mochila","Objets de l’inventaire"]),
    ("listShop", ["Shop items","商店商品","商店商品","ショップ商品","상점 상품","Artículos de la tienda","Articles de la boutique"]),
    ("listChoices", ["Choices","选项列表","選項列表","選択肢一覧","선택지 목록","Lista de opciones","Liste de choix"]),
    ("listEmpty", ["Nothing here yet","暂无内容","暫無內容","まだありません","아직 없음","Aún no hay contenido","Rien pour l’instant"]),
    ("firstPage", ["Previous","上一页","上一頁","前へ","이전","Anterior","Précédent"]),
    ("nextPage", ["Next","下一页","下一頁","次へ","다음","Siguiente","Suivant"]),
    ("addChoice", ["Add choice","添加选项","新增選項","選択肢を追加","선택지 추가","Añadir opción","Ajouter un choix"]),
    ("removeChoice", ["Remove choice","删除选项","刪除選項","選択肢を削除","선택지 삭제","Quitar opción","Supprimer le choix"]),
    ("transition", ["Entrance","入场动画","入場動畫","登場アニメ","등장 애니메이션","Animación de entrada","Animation d’entrée"]),
    ("fade", ["Fade","淡入","淡入","フェード","페이드","Fundido","Fondu"]),
    ("slide", ["Slide","滑入","滑入","スライド","슬라이드","Deslizamiento","Glissement"]),
    ("zoom", ["Zoom","缩放","縮放","ズーム","줌","Zoom","Zoom"]),
    ("duration", ["Duration","动画时长","動畫時長","継続時間","지속 시간","Duración","Durée"]),
    ("widgetClock", ["Timer","计时器","計時器","タイマー","타이머","Temporizador","Minuteur"]),
    ("pageBackground", ["Page background","页面底色","頁面底色","ページの背景色","페이지 배경색","Fondo de página","Fond de page"]),
    ("widgetCopy", ["Copy","复制控件","複製元件","コピー","복사","Copiar","Copier"]),
    ("widgetChoice", ["Choice","选项","選項","選択肢","선택지","Opción","Choix"]),
    ("widgetItem", ["Item","物品","物品","アイテム","아이템","Objeto","Objet"]),
    ("componentMissing", ["No data available for this gameplay","当前玩法无可用数据","目前玩法無可用資料","このゲームで利用できるデータがありません","현재 게임에서 사용할 수 있는 데이터가 없습니다","Sin datos disponibles para este juego","Aucune donnée disponible pour ce jeu"]),
    ("showValue", ["Show value","显示数值","顯示數值","数値を表示","값 표시","Mostrar valor","Afficher la valeur"]),
    ("widgetQuest", ["Quest","任务","任務","クエスト","퀘스트","Misión","Quête"]),
    ("widgetRadar", ["Radar","雷达","雷達","レーダー","레이더","Radar","Radar"]),
    ("widgetTeam", ["Faction","阵营","陣營","陣営","진영","Bando","Camp"]),
    ("widgetGrid", ["Grid","网格","網格","グリッド","그리드","Cuadrícula","Grille"]),
    ("menuRequired", ["Set up a menu entry first","请先配置菜单入口","請先配置選單入口","先にメニュー項目を設定してください","먼저 메뉴 항목을 설정하세요","Configura antes una entrada de menú","Configurez d’abord une entrée de menu"]),
];

/// 未登记键返回空串，语言索引越界时回退英语。
/// 只对本表做精确匹配，不回退到 hud_copy，也不做大小写或前缀模糊匹配。
pub(super) fn tr(i: usize, key: &str) -> &'static str {
    WORDS.iter().find(|(k, _)| *k == key)
        .map_or("", |(_, values)| values.get(i).copied().unwrap_or(values[0]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// 需求清单的全部键，顺序即登记顺序。
    const KEYS: &[&str] = &[
        "widgetImage", "widgetList", "widgetMap", "widgetRoster", "widgetGauge", "widgetCompass",
        "widgetSteps", "widgetStats", "fitContain", "fitCover", "fitStretch", "fitNine",
        "sliceBorder", "pickPng", "dropPng", "badPng", "missingPng", "skin", "frameSkin",
        "badgeSkin", "starSkin", "heartSkin", "source", "listFields", "listChapters", "listBag",
        "listShop", "listChoices", "listEmpty", "firstPage", "nextPage", "addChoice",
        "removeChoice", "transition", "fade", "slide", "zoom", "duration", "widgetClock",
        "pageBackground", "widgetCopy", "widgetChoice", "widgetItem", "componentMissing",
        "showValue", "widgetQuest", "widgetRadar", "widgetTeam", "widgetGrid", "menuRequired",
    ];

    /// 简中列与 KEYS 一一对应，必须与需求清单逐字一致，作为其余六语的语义基准。
    const ZH: &[&str] = &[
        "图片", "列表", "小地图", "队伍", "环形仪表", "指南针", "关卡路线", "属性",
        "等比适应", "裁切填充", "拉伸", "九宫格", "九宫格边距", "选择 PNG", "拖入 PNG",
        "请使用单张有效 PNG（不超过 2 MB 和 1024 × 1024）", "图片不可用", "图片素材", "边框",
        "徽章", "星标", "生命", "数据来源", "界面读数", "关卡目录", "背包物品", "商店商品",
        "选项列表", "暂无内容", "上一页", "下一页", "添加选项", "删除选项", "入场动画", "淡入",
        "滑入", "缩放", "动画时长", "计时器", "页面底色", "复制控件", "选项", "物品",
        "当前玩法无可用数据", "显示数值", "任务", "雷达", "阵营", "网格", "请先配置菜单入口",
    ];

    #[test]
    fn registry_matches_requested_keys_without_duplicates() {
        assert_eq!(KEYS.len(), 50);
        assert_eq!(ZH.len(), KEYS.len());
        assert_eq!(WORDS.len(), KEYS.len());
        // 需求清单自身不得重复。
        let mut requested = BTreeSet::new();
        for key in KEYS {
            assert!(requested.insert(key), "duplicate requested key {key}");
        }
        // 登记表不得重复，且顺序与需求清单一致，便于逐行对照审阅。
        let mut seen = BTreeSet::new();
        for ((key, _), want) in WORDS.iter().zip(KEYS) {
            assert!(seen.insert(*key), "duplicate key {key}");
            assert_eq!(*key, *want);
        }
    }

    #[test]
    fn every_key_has_seven_non_empty_values_and_falls_back_to_english() {
        for key in KEYS {
            for language in 0..7 {
                assert!(!tr(language, key).trim().is_empty(), "{key} {language}");
            }
            // 越界一律英语：首个越界下标与 usize::MAX 都回退到第 0 列。
            assert_eq!(tr(7, key), tr(0, key));
            assert_eq!(tr(usize::MAX, key), tr(0, key));
        }
    }

    #[test]
    fn unknown_key_is_empty_even_when_language_is_out_of_range() {
        assert_eq!(tr(0, "unknown"), "");
        assert_eq!(tr(usize::MAX, "unknown"), "");
        // 大小写不同即未知键，不做模糊匹配。
        assert_eq!(tr(1, "WidgetImage"), "");
        // hud_copy 的键不在本表，两张表互不兜底。
        assert_eq!(tr(1, "widgetText"), "");
        assert_eq!(tr(1, ""), "");
    }

    #[test]
    fn simplified_chinese_matches_requested_copy() {
        for (key, want) in KEYS.iter().zip(ZH) {
            assert_eq!(tr(1, key), *want, "{key}");
        }
    }

    #[test]
    fn vocabulary_follows_hud_copy_for_shared_terms() {
        // 生命、背包、商店、菜单、介面等词沿用 hud_copy 既有译法，避免同一界面两种叫法。
        let health = ["Health", "生命", "生命", "体力", "체력", "Salud", "Vie"];
        for (language, want) in health.iter().enumerate() {
            assert_eq!(tr(language, "heartSkin"), *want);
        }
        assert_eq!(tr(5, "listBag"), "Objetos de la mochila");
        assert_eq!(tr(6, "listShop"), "Articles de la boutique");
        assert_eq!(tr(2, "widgetCopy"), "複製元件");
        assert_eq!(tr(3, "widgetCopy"), "コピー");
        assert_eq!(tr(2, "menuRequired"), "請先配置選單入口");
        assert_eq!(tr(0, "menuRequired"), "Set up a menu entry first");
    }
}
