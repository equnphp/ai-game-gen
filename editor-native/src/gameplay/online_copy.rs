//! 玩家社交界面短文案；语言顺序为英、简中、繁中、日、韩、西、法。

const LABELS: &[(&str, [&str; 7])] = &[
    ("explore", ["Explore together","组队探索","組隊探索","協力探索","함께 탐험","Explorar en equipo","Explorer ensemble"]),
    ("exploreShare", ["Share map settings and controls. Pickups count for the whole party.","发送地图参数和操作。全队共享拾取进度。","傳送地圖參數和操作。全隊共享拾取進度。","地図の設定と操作を送信します。収集状況は全員で共有します。","맵 설정과 조작을 전송합니다. 팀 전체가 수집 진행도를 공유합니다.","Se envían parámetros del mapa y controles. La recogida se comparte con el equipo.","Envoi des paramètres de carte et des commandes. La collecte est commune au groupe."]),
    ("together", ["Play together", "联机闯关", "連線闖關", "協力プレイ", "함께 플레이", "Jugar en equipo", "Jouer ensemble"]),
    ("share", ["Share course numbers and controls. Collect the letters and finish together.", "发送赛道数值和操作。全队收齐信件，一起到终点。", "傳送賽道數值和操作。全隊收齊信件，一起到終點。", "コースの数値と操作を送信します。手紙を集め全員でゴール。", "코스 수치와 조작을 전송합니다. 편지를 모아 함께 도착하세요.", "Se envían datos de pista y controles. Recoged las cartas y llegad juntos.", "Envoi des paramètres du parcours et des commandes. Rassemblez les lettres et arrivez ensemble."]),
    ("waiting", ["Waiting", "等队友", "等隊友", "待機中", "대기", "Esperando", "En attente"]),
    ("complete", ["Victory", "全队通关", "全隊通關", "全員クリア", "팀 승리", "Victoria", "Victoire"]),
    ("collected", ["Letters", "信件", "信件", "手紙", "편지", "Cartas", "Lettres"]),
    ("goal", ["Finish together", "全队抵达终点", "全隊抵達終點", "全員でゴール", "모두 도착", "Llegad juntos", "Arrivée groupée"]),
    ("left", ["Left", "向左", "向左", "左", "왼쪽", "Izquierda", "Gauche"]),
    ("jump", ["Jump", "跳跃", "跳躍", "ジャンプ", "점프", "Saltar", "Sauter"]),
    ("right", ["Right", "向右", "向右", "右", "오른쪽", "Derecha", "Droite"]),
    ("online", ["Player social", "玩家社交", "玩家社交", "プレイヤー交流", "플레이어 교류", "Social de jugadores", "Social joueurs"]),
    ("server", ["Social server address", "社交服务地址", "社交服務地址", "交流サーバーのアドレス", "소셜 서버 주소", "Dirección del servidor social", "Adresse du serveur social"]),
    ("token", ["Session credential", "本次登录凭证", "本次登入憑證", "今回のログイン認証情報", "이번 로그인 인증 정보", "Credencial de esta sesión", "Identifiant de cette session"]),
    ("connect", ["Connect", "连接", "連線", "接続", "연결", "Conectar", "Connecter"]),
    ("sync", ["Refresh", "刷新", "重新整理", "更新", "새로고침", "Actualizar", "Actualiser"]),
    ("me", ["Me", "我", "我", "自分", "나", "Yo", "Moi"]),
    ("friends", ["Friends", "好友", "好友", "フレンド", "친구", "Amigos", "Amis"]),
    ("requests", ["Friend requests", "好友申请", "好友邀請", "フレンド申請", "친구 요청", "Solicitudes de amistad", "Demandes d’ami"]),
    ("invites", ["Party invitations", "组队邀请", "組隊邀請", "パーティー招待", "파티 초대", "Invitaciones al grupo", "Invitations au groupe"]),
    ("party", ["Party", "队伍", "隊伍", "パーティー", "파티", "Grupo", "Groupe"]),
    ("player", ["Player ID", "玩家编号", "玩家編號", "プレイヤーID", "플레이어 ID", "ID de jugador", "ID du joueur"]),
    ("message", ["Message", "消息", "訊息", "メッセージ", "메시지", "Mensaje", "Message"]),
    ("request", ["Add friend", "加好友", "加好友", "フレンド申請", "친구 추가", "Añadir amigo", "Ajouter un ami"]),
    ("accept", ["Accept", "接受", "接受", "承認", "수락", "Aceptar", "Accepter"]),
    ("decline", ["Decline", "拒绝", "拒絕", "拒否", "거절", "Rechazar", "Refuser"]),
    ("invite", ["Invite to party", "邀入队", "邀入隊", "パーティーに招待", "파티에 초대", "Invitar al grupo", "Inviter au groupe"]),
    ("join", ["Join", "加入", "加入", "参加", "참가", "Unirse", "Rejoindre"]),
    ("leave", ["Leave party", "离队", "離隊", "パーティーを抜ける", "파티 나가기", "Salir del grupo", "Quitter le groupe"]),
    ("direct", ["Direct message", "私聊", "私聊", "個別メッセージ", "개인 메시지", "Mensaje privado", "Message privé"]),
    ("send", ["Send to party", "发到队伍", "傳送到隊伍", "パーティーに送信", "파티에 보내기", "Enviar al grupo", "Envoyer au groupe"]),
    ("block", ["Block", "屏蔽", "封鎖", "ブロック", "차단", "Bloquear", "Bloquer"]),
    ("unblock", ["Unblock", "解除屏蔽", "解除封鎖", "ブロック解除", "차단 해제", "Desbloquear", "Débloquer"]),
    ("blocked", ["Blocked", "已屏蔽", "已封鎖", "ブロック済み", "차단됨", "Bloqueados", "Bloqués"]),
    ("remove", ["Remove friend", "删除好友", "刪除好友", "フレンドを削除", "친구 삭제", "Eliminar amigo", "Retirer des amis"]),
    ("disconnect", ["Disconnect", "断开", "中斷連線", "切断", "연결 해제", "Desconectar", "Déconnecter"]),
    ("failed", ["Connection failed", "连接失败", "連線失敗", "接続に失敗", "연결 실패", "Falló la conexión", "Échec de la connexion"]),
    ("retry", ["Check original request", "核对原请求", "核對原請求", "元のリクエストを確認", "원래 요청 확인", "Revisar la solicitud original", "Vérifier la demande initiale"]),
    ("pending", ["Connecting", "正在连接", "正在連線", "接続中", "연결 중", "Conectando", "Connexion en cours"]),
    ("confirm", ["Tap again to confirm", "再点确认", "再點確認", "もう一度押して確定", "다시 눌러 확인", "Pulsa de nuevo para confirmar", "Appuyer à nouveau pour confirmer"]),
    ("game", ["Game ID", "作品标识", "作品識別碼", "作品ID", "작품 ID", "ID del juego", "ID du jeu"]),
    ("hint", ["Use a trusted service. Leaving this page disconnects.", "只使用可信服务，离开此页会断开连接。", "只使用可信服務，離開此頁會中斷連線。", "信頼できるサービスのみ使用してください。このページを離れると切断されます。", "신뢰할 수 있는 서비스만 사용하세요. 이 페이지를 벗어나면 연결이 해제됩니다.", "Usa solo servicios de confianza. Al salir de esta página se desconecta.", "Utilisez un service fiable. Quitter cette page met fin à la connexion."]),
];

/// 未知语言回退英语；未知键返回空串，避免把键名显示给玩家。
pub(crate) fn tr(i: usize, k: &str) -> &'static str {
    LABELS.iter().find(|(key, _)| *key == k)
        .map_or("", |(_, words)| words.get(i).copied().unwrap_or(words[0]))
}
