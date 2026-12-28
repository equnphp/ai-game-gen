// 手机端连续对话生成状态与试玩入口文案 15 条，列序：英/简中/繁中/日/韩/西/法。
pub(super) const RUNTIME: [[&str; 7]; 15] = [
    ["Generating", "正在生成", "正在生成", "生成中", "생성 중", "Generando", "Génération en cours"],
    ["Stop generating", "停止生成", "停止生成", "生成を停止", "생성 중지", "Detener la generación", "Arrêter la génération"],
    ["Stopping", "正在停止", "正在停止", "停止中", "중지 중", "Deteniendo", "Arrêt en cours"],
    ["Stopped; edit and resend", "已停止，可修改后重新发送", "已停止，可修改後重新傳送", "停止しました。編集して再送信できます", "중지됨. 수정한 후 다시 보낼 수 있습니다", "Detenido; edita y vuelve a enviar", "Arrêté ; modifiez puis renvoyez"],
    ["Generating; content not confirmed yet", "生成中，内容尚未确认", "生成中，內容尚未確認", "生成中です。内容はまだ確認されていません", "생성 중이며 내용이 아직 확인되지 않았습니다", "Generando; el contenido aún no está confirmado", "Génération en cours ; le contenu n'est pas encore confirmé"],
    ["Create a playable from this chat", "根据对话制作试玩", "根據對話製作試玩", "会話から試遊版を作成", "대화로 체험판 만들기", "Crear una demo con la conversación", "Créer une démo à partir de la conversation"],
    ["View requirements", "查看制作要求", "查看製作要求", "作成要件を表示", "제작 요건 보기", "Ver los requisitos", "Voir les exigences"],
    ["Summary of earlier decisions", "较早的决定摘要", "較早的決定摘要", "以前の決定のまとめ", "이전 결정 요약", "Resumen de decisiones anteriores", "Résumé des décisions antérieures"],
    ["Only cites content you confirmed; the full conversation stays on this device.", "只引用你确认过的内容，完整对话仍保存在本机。", "只引用你確認過的內容，完整對話仍保存在本機。", "確認済みの内容のみ引用します。会話全文は端末に保存されます。", "확인한 내용만 인용하며 전체 대화는 기기에 저장됩니다.", "Solo cita el contenido que confirmaste; la conversación completa sigue en el dispositivo.", "Ne cite que le contenu confirmé ; la conversation complète reste sur cet appareil."],
    ["Stopped without confirmation; check the original task", "停止未确认，请查看原任务", "停止未確認，請查看原任務", "停止は未確認です。元のタスクを確認してください", "중지가 확인되지 않았습니다. 원래 작업을 확인하세요", "Detención sin confirmar; revisa la tarea original", "Arrêt non confirmé ; consultez la tâche d'origine"],
    ["Playable plan ready; review and save", "已生成试玩方案，请检查后保存", "已生成試玩方案，請檢查後儲存", "試遊案を生成しました。確認して保存してください", "체험 계획이 생성되었습니다. 확인 후 저장하세요", "Plan de demo generado; revísalo y guarda", "Plan de démo généré ; vérifiez puis enregistrez"],
    ["Edit requirements", "修改要求", "修改要求", "要件を編集", "요건 수정", "Editar requisitos", "Modifier les exigences"],
    ["Close local task", "结束本机任务", "結束本機任務", "端末のタスクを終了", "기기 작업 종료", "Cerrar tarea local", "Fermer la tâche locale"],
    ["No automatic retry. Provider usage remains unknown.", "结束后不会重发，模型用量仍待核实。", "結束後不會重送，模型用量仍待核實。", "再送しません。利用量は未確認です。", "재전송하지 않습니다. 사용량은 미확인입니다.", "Sin reenvío. Uso del modelo sin confirmar.", "Aucun renvoi. Utilisation du modèle à vérifier."],
    ["Decisions, plan and game rules", "选择、方案和生成规则", "選擇、方案和生成規則", "選択、計画、生成ルール", "선택, 계획 및 생성 규칙", "Decisiones, plan y reglas", "Décisions, plan et règles"],
];
