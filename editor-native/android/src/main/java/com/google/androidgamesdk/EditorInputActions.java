package com.google.androidgamesdk;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.text.Editable;
import android.text.Selection;
import android.text.InputType;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.InputMethodManager;
import android.view.inputmethod.EditorInfo;
import com.google.androidgamesdk.gametextinput.InputConnection;
import com.google.androidgamesdk.gametextinput.Settings;
import com.google.androidgamesdk.gametextinput.State;

/** GameActivity 4.4.0 以包内字段保存唯一的连接，系统输入法与 JNI 必须共用该对象。 */
public final class EditorInputActions {
    private EditorInputActions() {}

    public static void install(GameActivity owner, GameActivity.InputEnabledSurfaceView view) {
        EditorInfo info = view.getEditorInfo();
        Settings settings = new Settings(info, info.inputType == 0);
        view.mInputConnection = new InputConnection(owner, view, settings) {
            private boolean deleteSelection(int before, int after) {
                if ((before != 1 || after != 0) && (before != 0 || after != 1)) return false;
                Editable value = getEditable();
                if (value == null) return false;
                int start = Selection.getSelectionStart(value);
                int end = Selection.getSelectionEnd(value);
                if (start < 0 || end < 0 || start == end) return false;
                // Gboard 退格以 deleteSurroundingText(1,0) 到达；有选区时应先删除选中的字符。
                beginBatchEdit();
                try {
                    finishComposingText();
                    setSelection(start, end);
                    return commitText("", 1);
                } finally {
                    endBatchEdit();
                }
            }

            @Override public boolean deleteSurroundingText(int before, int after) {
                return deleteSelection(before, after) || super.deleteSurroundingText(before, after);
            }

            @Override public boolean deleteSurroundingTextInCodePoints(int before, int after) {
                return deleteSelection(before, after) || super.deleteSurroundingTextInCodePoints(before, after);
            }

            @Override
            public boolean setSelection(int start, int end) {
                boolean accepted = super.setSelection(start, end);
                Editable editable = getEditable();
                if (accepted && editable != null && getListener() != null) {
                    int anchor = Selection.getSelectionStart(editable);
                    int cursor = Selection.getSelectionEnd(editable);
                    int first = BaseInputConnection.getComposingSpanStart(editable);
                    int last = BaseInputConnection.getComposingSpanEnd(editable);
                    // SDK 的单独 setSelection 没有批次回调。同步真实选区后系统续输/退格才不会沿用旧光标。
                    getEditorInfo().initialSelStart = anchor;
                    getEditorInfo().initialSelEnd = cursor;
                    InputMethodManager ime = owner.getSystemService(InputMethodManager.class);
                    if (ime != null) ime.updateSelection(view, anchor, cursor, first, last);
                    getListener().stateChanged(new State(editable.toString(), anchor, cursor, first, last), false);
                }
                return accepted;
            }
            @Override
            public boolean performContextMenuAction(int action) {
                Editable editable = getEditable();
                if (action == android.R.id.selectAll && editable != null) {
                    return setSelection(0, editable.length());
                }
                if (action != android.R.id.copy && action != android.R.id.cut &&
                        action != android.R.id.paste && action != android.R.id.pasteAsPlainText) {
                    return super.performContextMenuAction(action);
                }
                // 剪贴板仅在用户调用编辑命令时访问。只接收文本，不打开剪贴项中的 URI。
                ClipboardManager clipboard = owner.getSystemService(ClipboardManager.class);
                if (clipboard == null) return false;
                if (action == android.R.id.paste || action == android.R.id.pasteAsPlainText) {
                    ClipData clip = clipboard.getPrimaryClip();
                    if (clip == null || clip.getItemCount() == 0) return false;
                    CharSequence text = clip.getItemAt(0).getText();
                    return text != null && commitText(text.toString(), 1);
                }
                CharSequence selection = getSelectedText(0);
                if (selection == null || selection.length() == 0) return false;
                clipboard.setPrimaryClip(ClipData.newPlainText("", selection.toString()));
                return action != android.R.id.cut || commitText("", 1);
            }
        }.setListener(owner);
    }

    public static boolean commitKey(GameActivity.InputEnabledSurfaceView surface, int code) {
        if (surface == null || surface.mInputConnection == null) return false;
        InputConnection connection = surface.mInputConnection;
        Editable value = connection.getEditable();
        // 组合中的候选、控制键和快捷键仍交给系统。直接字符与软键盘共用缓冲和选区，
        // 避免先经 egui 插入字符，再被较早的整段输入法快照覆盖。
        if (value == null || BaseInputConnection.getComposingSpanStart(value) >= 0
                || Selection.getSelectionStart(value) < 0 || Selection.getSelectionEnd(value) < 0) {
            return false;
        }
        return connection.commitText(new String(Character.toChars(code)), 1);
    }

    public static void apply(GameActivity owner, GameActivity.InputEnabledSurfaceView surface,
                             State value, boolean newField, boolean multiline,boolean secret) {
        if (surface == null) return;
        InputConnection connection = surface.mInputConnection;
        if (newField) {
            EditorInfo info = connection.getEditorInfo();
            info.inputType = InputType.TYPE_CLASS_TEXT | (multiline ? InputType.TYPE_TEXT_FLAG_MULTI_LINE : 0);
            info.imeOptions = (info.imeOptions & ~EditorInfo.IME_MASK_ACTION) |
                    (multiline ? EditorInfo.IME_ACTION_NONE : EditorInfo.IME_ACTION_DONE);
            // 社交凭据禁用候选学习和全屏明文提取，普通字段切回原有输入类型。
            if(secret) {
                info.inputType=InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
                info.imeOptions|=EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING|EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            }
            connection.setEditorInfo(info);
        } else if (value.text.contentEquals(connection.getEditable())) {
            connection.finishComposingText();
            connection.setSelection(value.selectionStart, value.selectionEnd);
            return;
        }
        owner.setTextInputState(value);
    }
}
