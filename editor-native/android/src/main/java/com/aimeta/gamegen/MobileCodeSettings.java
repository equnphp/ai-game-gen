package com.aimeta.gamegen;

import android.app.Activity;
import android.app.AlertDialog;
import android.text.InputFilter;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.Toast;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Locale;

/** Android 的一次性安全输入框，绝不回显已有密钥，不进入 egui 输入镜像与项目历史。 */
final class MobileCodeSettings {
    private static final String[][] COPY = {
        {"New API key", "输入新密钥", "輸入新金鑰", "新しい API キー", "새 API 키", "Nueva clave API", "Nouvelle clé API"},
        {"Saved on this device", "已加密保存在本机", "已加密儲存在本機", "この端末に保存しました", "기기에 저장됨", "Guardada en este dispositivo", "Enregistrée sur cet appareil"},
        {"Could not save the key", "密钥未保存，请检查后再试", "金鑰未儲存，請檢查後重試", "キーを保存できません", "키를 저장할 수 없습니다", "No se pudo guardar la clave", "Enregistrement impossible"},
        {"Volcengine Ark · Pay per use", "火山方舟 · 按量计费", "火山方舟 · 按量計費", "Volcengine Ark · 従量課金", "Volcengine Ark · 사용량별 과금", "Volcengine Ark · Pago por uso", "Volcengine Ark · Facturation à l’usage"}
    };

    static void show(Activity owner) {
        if (owner.isDestroyed() || owner.isFinishing()) return;
        Locale locale=owner.getResources().getConfiguration().getLocales().get(0);
        int lang=switch(locale.getLanguage()){
            case "zh" -> "Hant".equals(locale.getScript()) || "TW".equals(locale.getCountry())
                         || "HK".equals(locale.getCountry()) ? 2 : 1;
            case "ja" -> 3; case "ko" -> 4; case "es" -> 5; case "fr" -> 6;
            default -> 0;
        };
        EditText field=new EditText(owner);
        field.setHint(COPY[0][lang]); field.setSaveEnabled(false); field.setSingleLine(true);
        field.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_PASSWORD);
        field.setTextDirection(View.TEXT_DIRECTION_LTR);
        field.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        field.setImeOptions(EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING|EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        field.setFilters(new InputFilter[]{new InputFilter.LengthFilter(8193)});
        int gap=Math.round(owner.getResources().getDisplayMetrics().density*22);
        android.widget.FrameLayout box=new android.widget.FrameLayout(owner);
        box.setPadding(gap,0,gap,0);
        box.addView(field);
        AlertDialog dialog=new AlertDialog.Builder(owner)
            .setTitle("OpenCode · " + MobileCode.MODEL.toUpperCase(java.util.Locale.ROOT))
            .setMessage(COPY[3][lang]+"\n"+MobileCode.BASE)
            .setView(box)
            .setNegativeButton(android.R.string.cancel,null)
            .setPositiveButton(android.R.string.ok,(d,which)->{
                byte[] bytes=field.getText().toString().getBytes(StandardCharsets.UTF_8);
                field.getText().clear();
                new Thread(()->{
                    boolean ok=MobileCodeSecret.save(owner.getApplicationContext(),bytes);
                    Arrays.fill(bytes,(byte)0);
                    owner.runOnUiThread(()->{
                        if (!owner.isDestroyed() && !owner.isFinishing())
                            Toast.makeText(owner,COPY[ok?1:2][lang],Toast.LENGTH_SHORT).show();
                    });
                },"gg-save-model").start();
            }).create();
        dialog.setOnDismissListener(d->field.getText().clear());
        dialog.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        dialog.show();
    }
}
