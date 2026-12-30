package com.aimeta.gamegen;

import com.google.androidgamesdk.gametextinput.State;
import org.json.JSONException;
import org.json.JSONObject;

/** 把当前原生输入连接交给有焦点的 egui 文本框。文本和选区仅在内存中流转。 */
final class EditorTextInput {
    private final GameGenActivity activity;
    private String owner = "";
    private long generation;
    private long inputRevision;
    private boolean initializationPending;
    private boolean receiving;
    private State incoming;

    EditorTextInput(GameGenActivity activity) { this.activity = activity; }

    // 与切换字段、失焦共用一把锁。仅把虚拟键盘的直接字符提交给当前字段的真实输入连接。
    synchronized boolean commitHardwareKey(int code) {
        return receiving && !owner.isEmpty() && !initializationPending
                && activity.commitTextKey(code);
    }

    synchronized boolean receive(State value) {
        if (!receiving || value == null || value.text == null) return false;
        incoming = new State(value.text, value.selectionStart, value.selectionEnd,
                value.composingRegionStart, value.composingRegionEnd);
        inputRevision++;
        return true;
    }

    synchronized String exchange(String message) {
        try {
            JSONObject command = new JSONObject(message);
            String id = command.getString("id");
            switch (command.getString("op")) {
                case "read":
                    if (!id.equals(owner) || incoming == null) return "";
                    State value = incoming;
                    incoming = null;
                    return new JSONObject().put("text", value.text).put("start", value.selectionStart)
                            .put("end", value.selectionEnd).toString();
                case "blur":
                    if (id.equals(owner)) {
                        owner = "";
                        generation++;
                        receiving = false;
                        incoming = null;
                        initializationPending = false;
                    }
                    return "";
                case "bind":
                    boolean fieldChanged = !owner.equals(id);
                    boolean secret=command.optBoolean("secret",false);
                    boolean multiline = command.getBoolean("multiline");
                    // 同一字段已有未读输入时，旧的编辑器镜像不得覆盖它。
                    if (!fieldChanged && incoming != null) return "";
                    if (fieldChanged) initializationPending = true;
                    boolean newField = initializationPending;
                    owner = id;
                    long current = ++generation;
                    long revision = inputRevision;
                    if (newField) {
                        receiving = false;
                        incoming = null;
                    }
                    State state = new State(command.getString("text"), command.getInt("start"),
                            command.getInt("end"), -1, -1);
                    activity.runOnUiThread(() -> apply(current, revision, state, newField, multiline,secret));
                    return "";
                default: return "";
            }
        } catch (JSONException invalid) { return ""; }
    }

    private synchronized void apply(long current, long revision, State value, boolean newField, boolean multiline,boolean secret) {
        if (current != generation || activity.isDestroyed()) return;
        // 排队期间即使输入已被读取，也不能再应用先于该输入的旧镜像。
        if (!newField && revision != inputRevision) return;
        receiving = false;
        try {
            activity.applyText(value, newField, multiline,secret);
            // 只有当前代次实际完成初始化，后续同字段绑定才可走普通更新。
            if (current == generation && newField) initializationPending = false;
        } finally {
            if (current == generation) receiving = true;
        }
    }
}
