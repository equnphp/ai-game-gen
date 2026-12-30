//! 游戏界面短文案：英语、简中、繁中、日语、韩语、西班牙语、法语。

const WORDS: &[(&str, [&str; 7])] = &[
    ("replay", ["Replay to refresh the preview", "重新试玩后刷新预览", "重新試玩後更新預覽", "再プレイで更新", "다시 플레이하여 갱신", "Vuelve a jugar para actualizar la vista", "Rejouez pour actualiser l’aperçu"]),
    ("layout", ["HUD layout","读数布局","讀數配置","表示の配置","표시 배치","Diseño del HUD","Disposition ATH"]),
    ("gap", ["Gap","间距","間距","間隔","간격","Espaciado","Espacement"]),
    ("landscape", ["Landscape columns","横屏列数","橫向欄數","横画面の列数","가로 화면 열","Columnas en horizontal","Colonnes en paysage"]),
    ("inherit", ["Default","跟随全局","跟隨全域","既定","기본값","General","Par défaut"]),
    ("wide", ["Full row","独占一行","獨占一行","一行全体","한 줄 전체","Fila entera","Ligne entière"]),
    ("center", ["Center","居中","置中","中央","가운데","Centrar","Centrer"]),
    ("meter", ["Progress","进度条","進度條","進捗バー","진행 바","Progreso","Progression"]),
    ("resetLayout", ["Reset HUD layout","恢复默认布局","恢復預設配置","配置を戻す","기본 배치 복원","Restablecer diseño","Rétablir la disposition"]),
    ("ui", ["Game UI", "游戏界面", "遊戲介面", "ゲーム画面", "게임 화면", "Interfaz de juego", "Interface de jeu"]),
    ("design", ["Edit UI", "编辑界面", "編輯介面", "画面を編集", "화면 편집", "Editar interfaz", "Modifier l’interface"]),
    ("add", ["Add UI", "添加界面", "新增介面", "画面を追加", "화면 추가", "Añadir interfaz", "Ajouter une interface"]),
    ("remove", ["Remove UI", "移除界面", "移除介面", "画面を削除", "화면 제거", "Quitar interfaz", "Retirer l’interface"]),
    ("theme", ["Colors", "配色", "配色", "配色", "색상", "Colores", "Couleurs"]),
    ("dock", ["Position", "停靠位置", "停靠位置", "配置位置", "배치 위치", "Posición", "Position"]),
    ("top", ["Top", "顶部", "頂部", "上", "위", "Arriba", "Haut"]),
    ("bottom", ["Bottom", "底部", "底部", "下", "아래", "Abajo", "Bas"]),
    ("size", ["Text size", "字号", "字號", "文字サイズ", "글자 크기", "Tamaño de letra", "Taille du texte"]),
    ("corner", ["Corners", "圆角", "圓角", "角の丸み", "모서리 둥글기", "Esquinas", "Coins arrondis"]),
    ("columns", ["Columns", "列数", "欄數", "列数", "열 수", "Columnas", "Colonnes"]),
    ("motion", ["Animation", "动效", "動效", "アニメーション", "애니메이션", "Animación", "Animation"]),
    ("on", ["On", "开", "開", "オン", "켜짐", "Sí", "Activé"]),
    ("off", ["Off", "关", "關", "オフ", "꺼짐", "No", "Désactivé"]),
    ("fields", ["Live data", "实时数据", "即時資料", "リアルタイムデータ", "실시간 데이터", "Datos en vivo", "Données en direct"]),
    ("chapter", ["Chapter", "章节", "章節", "章", "챕터", "Capítulo", "Chapitre"]),
    ("title", ["Level name", "关卡名", "關卡名稱", "ステージ名", "스테이지 이름", "Nombre del nivel", "Nom du niveau"]),
    ("genre", ["Genre", "类型", "類型", "ジャンル", "장르", "Género", "Genre"]),
    ("status", ["Live status", "实时状态", "即時狀態", "現在の状態", "실시간 상태", "Estado actual", "État actuel"]),
    ("steps", ["Actions", "操作数", "操作數", "操作数", "조작 수", "Acciones", "Actions"]),
    ("health", ["Health", "生命", "生命", "体力", "체력", "Salud", "Vie"]),
    ("failures", ["Failures", "失败次数", "失敗次數", "失敗回数", "실패 횟수", "Fallos", "Échecs"]),
    ("pickups", ["Collected", "收集", "收集", "収集", "수집", "Recogidos", "Collectés"]),
    ("speed", ["Speed", "速度", "速度", "速度", "속도", "Velocidad", "Vitesse"]),
    ("laps", ["Laps", "圈数", "圈數", "周回数", "바퀴 수", "Vueltas", "Tours"]),
    ("stamina", ["Stamina", "体力", "體力", "スタミナ", "스태미나", "Resistencia", "Endurance"]),
    ("start", ["Start game", "开始游戏", "開始遊戲", "ゲーム開始", "게임 시작", "Iniciar juego", "Démarrer le jeu"]),
    ("settings", ["Display settings", "显示设置", "顯示設定", "表示設定", "화면 설정", "Ajustes de pantalla", "Affichage"]),
    ("large", ["Large text", "大字", "大字", "大きな文字", "큰 글씨", "Texto grande", "Grand texte"]),
    ("help", ["How to play", "玩法说明", "玩法說明", "遊び方", "게임 방법", "Cómo jugar", "Comment jouer"]),
    ("menu", ["Main menu", "主菜单", "主選單", "メインメニュー", "메인 메뉴", "Menú principal", "Menu principal"]),
    ("win", ["Challenge complete", "挑战成功", "挑戰成功", "チャレンジ成功", "도전 성공", "Desafío completado", "Défi réussi"]),
    ("lose", ["Challenge failed", "挑战失败", "挑戰失敗", "チャレンジ失敗", "도전 실패", "Desafío fallido", "Défi échoué"]),
    ("continue", ["Continue game", "继续游戏", "繼續遊戲", "ゲームを続ける", "게임 계속", "Continuar partida", "Continuer la partie"]),
    ("preview", ["Preview UI", "预览界面", "預覽介面", "画面をプレビュー", "화면 미리보기", "Vista previa", "Aperçu de l’interface"]),
    ("apply", ["Apply UI", "采用界面", "採用介面", "画面を適用", "화면 적용", "Aplicar interfaz", "Appliquer l’interface"]),
    ("back", ["Back", "返回", "返回", "戻る", "뒤로", "Volver", "Retour"]),
    ("intro", ["Introduction", "简介", "簡介", "紹介", "소개", "Introducción", "Présentation"]),
    ("name", ["Game title", "游戏标题", "遊戲標題", "ゲームタイトル", "게임 제목", "Título del juego", "Titre du jeu"]),
    ("contrast", ["Adjust color contrast", "请调整颜色对比度", "請調整顏色對比度", "色のコントラストを調整してください", "색상 대비를 조정하세요", "Ajusta el contraste de color", "Ajustez le contraste des couleurs"]),
    ("author", ["UI editor", "界面编辑", "介面編輯", "画面編集", "화면 편집", "Editor de interfaz", "Éditeur d’interface"]),
    ("binding", ["This game does not support this data", "当前玩法不支持此数据", "目前玩法不支援此資料", "このゲームではこのデータを使用できません", "현재 게임에서 이 데이터를 지원하지 않습니다", "Este juego no admite estos datos", "Ce jeu ne prend pas en charge ces données"]),
    ("reset", ["Reset", "重置", "重設", "リセット", "초기화", "Restablecer", "Réinitialiser"]),
];

/// 未登记键返回空串，语言索引越界时回退英语。
pub(crate) fn tr(i: usize, key: &str) -> &'static str {
    WORDS.iter().find(|(k, _)| *k == key)
        .map_or("", |(_, values)| values.get(i).copied().unwrap_or(values[0]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_requested_key_has_seven_values_and_english_fallback() {
        let keys = ["replay", "layout", "gap", "landscape", "inherit", "wide", "center", "meter", "resetLayout", "ui", "design", "add", "remove", "theme", "dock", "top", "bottom", "size", "corner", "columns", "motion", "on", "off", "fields", "chapter", "title", "genre", "status", "steps", "health", "failures", "pickups", "speed", "laps", "stamina", "start", "settings", "large", "help", "menu", "win", "lose", "continue", "preview", "apply", "back", "intro", "name", "contrast", "author", "binding", "reset"];
        assert_eq!(WORDS.len(), keys.len());
        let mut seen = BTreeSet::new();
        for key in keys {
            assert!(seen.insert(key));
            for language in 0..7 {
                assert!(!tr(language, key).trim().is_empty(), "{key} {language}");
            }
            assert_eq!(tr(usize::MAX, key), tr(0, key));
        }
        assert_eq!(tr(0, "unknown"), "");
        assert_eq!(tr(1, "UI"), "");
        assert_eq!(tr(1, "binding"), "当前玩法不支持此数据");
    }
}
