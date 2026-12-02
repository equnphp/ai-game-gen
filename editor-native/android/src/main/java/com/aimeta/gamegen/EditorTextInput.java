package com.aimeta.gamegen;

import com.google.androidgamesdk.gametextinput.State;
import org.json.JSONException;
import org.json.JSONObject;

/** 把当前原生输入连接交给有焦点的 egui 文本框。文本和选区仅在内存中流转。 */
final class EditorTextInput {
    private final GameGenActivity activity;
    private String owner = "";
    private long generation;
    private boolean receiving;
    private State incoming;

    EditorTextInput(GameGenActivity activity) { this.activity = activity; }

    synchronized boolean receive(State value) {
        if (!receiving || value == null || value.text == null) return false;
        incoming = new State(value.text, value.selectionStart, value.selectionEnd,
                value.composingRegionStart, value.composingRegionEnd);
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
                    }
                    return "";
                case "bind":
                    boolean newField = !owner.equals(id);
                    boolean multiline = command.getBoolean("multiline");
                    owner = id;
                    long current = ++generation;
                    receiving = false;
                    incoming = null;
                    State state = new State(command.getString("text"), command.getInt("start"),
                            command.getInt("end"), -1, -1);
                    activity.runOnUiThread(() -> apply(current, state, newField, multiline));
                    return "";
                default: return "";
            }
        } catch (JSONException invalid) { return ""; }
    }

    private synchronized void apply(long current, State value, boolean newField, boolean multiline) {
        if (current != generation || activity.isDestroyed()) return;
        // 输入法组合期间不回写镜像。仅字段切换或编辑器主动更改选区/正文时同步。
        activity.applyText(value, newField, multiline);
        receiving = true;
    }
}
