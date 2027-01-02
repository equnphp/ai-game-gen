//! 游戏界面短文案：英语、简中、繁中、日语、韩语、西班牙语、法语。

#[path="hud_component_copy.rs"]
mod components;
const WORDS: &[(&str, [&str; 7])] = &[
    ("score", ["Score","比分","比分","スコア","점수","Marcador","Score"]),
    ("overlay", ["Show in play","游玩时叠加","遊玩時疊加","プレイ中に表示","플레이 중 표시","Mostrar al jugar","Afficher en jeu"]),
    ("alignLeft", ["Left","左对齐","靠左","左揃え","왼쪽","Izquierda","Gauche"]),
    ("alignRight", ["Right","右对齐","靠右","右揃え","오른쪽","Derecha","Droite"]),
    ("pages", ["Custom pages", "自定义页面", "自訂頁面", "カスタムページ", "맞춤 페이지", "Páginas personalizadas", "Pages personnalisées"]),
    ("page", ["Page", "页面", "頁面", "ページ", "페이지", "Página", "Page"]),
    ("pageTitle", ["Page title", "页面标题", "頁面標題", "ページタイトル", "페이지 제목", "Título de página", "Titre de page"]),
    ("widgetText", ["Text", "文本", "文字", "テキスト", "텍스트", "Texto", "Texte"]),
    ("widgetButton", ["Button", "按钮", "按鈕", "ボタン", "버튼", "Botón", "Bouton"]),
    ("widgetPanel", ["Panel", "面板", "面板", "パネル", "패널", "Panel", "Panneau"]),
    ("moveWidget", ["Drag to move", "拖动位置", "拖曳移動", "ドラッグで移動", "끌어서 이동", "Mover", "Déplacer"]),
    ("resizeWidget", ["Drag to resize", "拖动缩放", "拖曳縮放", "ドラッグで拡縮", "끌어서 크기 조절", "Cambiar tamaño", "Redimensionner"]),
    ("dropPage", ["Delete page", "删除页面", "刪除頁面", "ページを削除", "페이지 삭제", "Eliminar página", "Supprimer la page"]),
    ("dropWidget", ["Delete widget", "删除控件", "刪除元件", "部品を削除", "위젯 삭제", "Eliminar control", "Supprimer le composant"]),
    ("pageLinked", ["Unlink page buttons first", "请先解除其他页面的跳转绑定", "請先解除其他頁面的跳轉綁定", "先にリンクを解除", "먼저 연결 해제", "Desvincula los botones", "Déliez d’abord les boutons"]),
    ("action", ["On tap", "点击动作", "點選動作", "タップ時", "탭 동작", "Al tocar", "Au toucher"]),
    ("height", ["Height", "高度", "高度", "高さ", "높이", "Altura", "Hauteur"]),
    ("badPage", ["Check page text and links", "请检查页面文字和跳转目标", "請檢查頁面文字和跳轉目標", "文字とリンクを確認", "텍스트 및 링크 확인", "Revisa el texto y los enlaces", "Vérifiez le texte et les liens"]),
    ("layerUp", ["Bring forward", "上移一层", "上移一層", "前面へ", "앞으로", "Adelantar", "Avancer"]),
    ("layerDown", ["Send backward", "下移一层", "下移一層", "背面へ", "뒤로", "Atrás", "Reculer"]),
    ("useCanvas", ["Drag to place","开启自由拖拽","開啟自由拖曳","自由に配置","자유 배치","Mover libremente","Placement libre"]),
    ("useBands", ["Back to rows","恢复分区布局","恢復分區配置","行配置に戻す","행 배치로 복귀","Volver a filas","Revenir aux rangées"]),
    ("noRoom", ["Not enough space","空间不足，使用分区显示","空間不足，使用分區顯示","スペース不足","공간 부족","Espacio insuficiente","Espace insuffisant"]),
    ("width", ["Width","宽度","寬度","幅","너비","Ancho","Largeur"]),
    ("menuBind", ["Menu actions","菜单与按钮事件","選單與按鈕事件","メニュー操作","메뉴 동작","Acciones de menú","Actions du menu"]),
    ("popup", ["Notice","弹窗","彈窗","お知らせ","안내","Aviso","Message"]),
    ("body", ["Message","弹窗正文","彈窗內文","本文","본문","Mensaje","Contenu"]),
    ("buttonLabel", ["Button text","按钮文字","按鈕文字","ボタン名","버튼 이름","Texto del botón","Texte du bouton"]),
    ("item", ["Item","商品","商品","商品","상품","Artículo","Article"]),
    ("material", ["Material","材料","材料","素材","재료","Material","Matériau"]),
    ("bag", ["Inventory","背包","背包","持ち物","가방","Mochila","Inventaire"]),
    ("shop", ["Shop","商店","商店","ショップ","상점","Tienda","Boutique"]),
    ("wallet", ["Starting coins","初始金币","初始金幣","初期コイン","시작 코인","Monedas iniciales","Solde initial"]),
    ("coins", ["Coins","金币","金幣","コイン","코인","Monedas","Pièces"]),
    ("price", ["Price","单价","單價","単価","가격","Precio","Prix"]),
    ("stock", ["Stock","库存","庫存","在庫","재고","Existencias","Stock"]),
    ("owned", ["Owned","持有","持有","所持数","보유","En posesión","Possédés"]),
    ("buy", ["Buy","购买","購買","買う","구매","Comprar","Acheter"]),
    ("sell", ["Sell","出售","出售","売る","판매","Vender","Vendre"]),
    ("bought", ["Purchased","购买成功","購買成功","購入しました","구매 완료","Compra realizada","Achat effectué"]),
    ("sold", ["Sold","出售成功","出售成功","売却しました","판매 완료","Venta realizada","Vente effectuée"]),
    ("noCoins", ["Not enough coins","金币不足","金幣不足","コイン不足","코인 부족","Faltan monedas","Solde insuffisant"]),
    ("tradeLimit", ["Transaction limit reached","交易记录已满","交易紀錄已滿","取引上限に達しました","거래 한도에 도달했습니다","Límite de operaciones alcanzado","Limite de transactions atteinte"]),
    ("stockEmpty", ["Sold out","已售罄","已售罄","売り切れ","품절","Agotado","Épuisé"]),
    ("bagEmpty", ["No items yet","背包暂无物品","背包暫無物品","持ち物なし","빈 가방","Mochila vacía","Inventaire vide"]),
    ("confirmTrade", ["Confirm exchange","确认交易","確認交易","取引を確定","거래 확인","Confirmar intercambio","Confirmer la transaction"]),
    ("cancelTrade", ["Cancel","取消交易","取消交易","キャンセル","취소","Cancelar","Annuler"]),
    ("shopChanged", ["Reopen to check the balance","请重新打开核对余额","請重新開啟核對餘額","再度開いて残高を確認","다시 열어 잔액 확인","Abre de nuevo para ver el saldo","Rouvrez pour vérifier le solde"]),
    ("lockedTrade", ["Trading unavailable","当前只能查看，无法交易","目前僅能檢視","現在は閲覧のみ","현재 보기 전용","Solo consulta","Consultation seule"]),
    ("trialMoney", ["Trial only · not saved","试玩交易不写入正式背包","試玩交易不寫入正式背包","体験版では保存されません","체험 거래는 저장되지 않음","Prueba sin guardar","Essai sans sauvegarde"]),
    ("badLayout", ["No layout change. Check positions, overlap and readouts.","布局未更改，请检查读数、位置及重叠","佈局未更改，請檢查讀數、位置及重疊","変更なし。項目・位置・重なりを確認","배치 변경 없음. 항목, 위치와 겹침 확인","Sin cambios. Revisa campos, posición y solapamientos.","Disposition inchangée. Vérifiez les champs et leur position."]),
    ("badMenu", ["Check button and item details","请检查按钮、弹窗和商品设置","請檢查按鈕與商品","ボタンと商品を確認","버튼과 상품 확인","Revisa botones y artículos","Vérifiez les boutons et articles"]),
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
    // 该值来自关卡模拟时序，等待时也可能增长。
    ("steps", ["Sim steps", "模拟步数", "模擬步數", "シミュレーション数", "시뮬레이션 단계", "Pasos de simulación", "Pas de simulation"]),
    ("health", ["Health", "生命", "生命", "体力", "체력", "Salud", "Vie"]),
    ("failures", ["Failures", "失败次数", "失敗次數", "失敗回数", "실패 횟수", "Fallos", "Échecs"]),
    ("pickups", ["Collected", "收集", "收集", "収集", "수집", "Recogidos", "Collectés"]),
    ("speed", ["Speed", "速度", "速度", "速度", "속도", "Velocidad", "Vitesse"]),
    ("laps", ["Laps", "圈数", "圈數", "周回数", "바퀴 수", "Vueltas", "Tours"]),
    // 冷却单位固定为模拟帧，过门数只计算当前圈。
    ("rank", ["Rank", "名次", "名次", "順位", "순위", "Posición", "Rang"]),
    ("allies", ["Allies alive", "存活队友", "存活隊友", "生存中の味方", "생존 아군", "Aliados vivos", "Alliés en vie"]),
    ("hostiles", ["Enemies alive", "存活敌人", "存活敵人", "生存中の敵", "생존 적군", "Enemigos vivos", "Ennemis en vie"]),
    // 编辑器保留完整说明，实时栏缩短单位，给窄屏双列的帧数留出空间。
    ("readyInLive", ["Cooldown (f)", "冷却（帧）", "冷卻（幀）", "待機 (F)", "대기 (F)", "Recarga (f)", "Recharge (i)"]),
    ("readyIn", ["Cooldown left (frames)", "剩余冷却（帧）", "剩餘冷卻（幀）", "残り待機フレーム", "남은 대기 프레임", "Recarga restante (fot.)", "Recharge restante (images)"]),
    ("gates", ["Lap checkpoints", "本圈检查点", "本圈檢查點", "周回の通過地点", "현재 랩 통과 지점", "Controles de vuelta", "Passages du tour"]),
    ("speedLimit", ["Top speed", "基础极速", "基礎極速", "最高速度", "최고 속도", "Vel. máxima", "Vitesse max."]),
    ("lastReading", ["Keep one field", "请至少保留一项读数", "請至少保留一項讀數", "1項目以上が必要です", "한 항목은 남겨 두세요", "Conserva un dato", "Gardez au moins une donnée"]),
    ("linkedReading", ["Unbind the widget first", "请先解除页面控件绑定", "請先解除頁面元件綁定", "先に部品の連携を解除", "먼저 위젯 연결을 해제하세요", "Desvincula el control", "Dissociez le composant"]),
    ("maxReadings", ["Six fields maximum", "最多显示六项读数", "最多顯示六項讀數", "最大6項目", "최대 6개 항목", "Máximo de seis datos", "Six données maximum"]),
    ("cooldownHelp", ["Player attack cooldown in simulation frames", "主控角色再次攻击前剩余的模拟帧数", "主控角色再次攻擊前剩餘的模擬幀數", "操作キャラが再攻撃できるまでのシミュレーションフレーム数", "주 캐릭터가 다시 공격하기까지 남은 시뮬레이션 프레임", "Fotogramas de simulación para el próximo ataque del jugador", "Images de simulation avant la prochaine attaque du joueur"]),
    ("stamina", ["Stamina", "体力", "體力", "スタミナ", "스태미나", "Resistencia", "Endurance"]),
    ("start", ["Start game", "开始游戏", "開始遊戲", "ゲーム開始", "게임 시작", "Iniciar juego", "Démarrer le jeu"]),
    ("settings", ["Display settings", "显示设置", "顯示設定", "表示設定", "화면 설정", "Pantalla", "Affichage"]),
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
        .map_or_else(||components::tr(i,key), |(_, values)| values.get(i).copied().unwrap_or(values[0]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_requested_key_has_seven_values_and_english_fallback() {
        let keys = ["speedLimit","lastReading","linkedReading","maxReadings","cooldownHelp","rank","allies","hostiles","readyIn","readyInLive","gates","score","overlay","alignLeft", "alignRight", "pages", "page", "pageTitle", "widgetText", "widgetButton", "widgetPanel", "moveWidget", "resizeWidget", "dropPage", "dropWidget", "pageLinked", "action", "height", "badPage", "layerUp", "layerDown", "useCanvas", "useBands", "noRoom", "width", "menuBind", "popup", "body", "buttonLabel", "item", "material", "bag", "shop", "wallet", "coins", "price", "stock", "owned", "buy", "sell", "bought", "sold", "noCoins", "tradeLimit", "stockEmpty", "bagEmpty", "confirmTrade", "cancelTrade", "shopChanged", "lockedTrade", "trialMoney", "badLayout", "badMenu", "replay", "layout", "gap", "landscape", "inherit", "wide", "center", "meter", "resetLayout", "ui", "design", "add", "remove", "theme", "dock", "top", "bottom", "size", "corner", "columns", "motion", "on", "off", "fields", "chapter", "title", "genre", "status", "steps", "health", "failures", "pickups", "speed", "laps", "stamina", "start", "settings", "large", "help", "menu", "win", "lose", "continue", "preview", "apply", "back", "intro", "name", "contrast", "author", "binding", "reset"];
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
