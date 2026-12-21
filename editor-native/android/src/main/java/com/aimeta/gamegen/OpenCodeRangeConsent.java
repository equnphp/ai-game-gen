package com.aimeta.gamegen;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.Application;
import android.os.Bundle;
import android.os.Looper;
import android.text.InputFilter;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.lang.ref.WeakReference;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * 仅在宿主后台线程的按钮请求中调用。使用 Android 系统凭据框，
 * 口令不交给游戏、聊天记录、输入法镜像、隔离进程或磁盘。
 */
public final class OpenCodeRangeConsent implements Application.ActivityLifecycleCallbacks {
    private final Activity owner;
    private final JSONObject prompt;
    private final CountDownLatch ready = new CountDownLatch(1);
    private final AtomicBoolean active = new AtomicBoolean(true);
    private final AtomicReference<byte[]> answer = new AtomicReference<>();
    private AlertDialog dialog;
    private EditText secret;
    private int lang;

    private OpenCodeRangeConsent(Activity owner, JSONObject prompt) {
        this.owner = owner;
        this.prompt = prompt;
    }

    // 仅阻塞调度器线程。超时、切后台、返回、旋转或活动销毁均不批准请求。
    public static byte[] ask(WeakReference<?> reference, String json) {
        if (Looper.myLooper() == Looper.getMainLooper() || reference == null) return null;
        Object target = reference.get();
        if (!(target instanceof Activity) ||
                !"com.aimeta.gamegen.GameGenActivity".equals(target.getClass().getName())) return null;
        Activity activity = (Activity) target;
        try {
            OpenCodeRangeConsent session = new OpenCodeRangeConsent(activity, new JSONObject(json));
            activity.runOnUiThread(session::open);
            try {
                if (!session.ready.await(180, TimeUnit.SECONDS)) return null;
                return session.answer.getAndSet(null);
            } catch (InterruptedException interrupted) {
                Thread.currentThread().interrupt();
                return null;
            } finally {
                session.active.set(false);
                activity.runOnUiThread(session::close);
            }
        } catch (JSONException | RuntimeException ignored) {
            return null;
        }
    }

    private String t(String en, String zh, String tw, String ja, String ko, String es, String fr) {
        return new String[]{en, zh, tw, ja, ko, es, fr}[lang];
    }

    private int dp(int n) {
        return Math.round(n * owner.getResources().getDisplayMetrics().density);
    }

    private void label(LinearLayout panel, String value) {
        TextView text = new TextView(owner);
        text.setText(value);
        text.setTextSize(15);
        text.setPadding(0, dp(8), 0, dp(4));
        panel.addView(text);
    }

    private EditText field(LinearLayout panel, String title, int type, int limit) {
        label(panel, title);
        EditText field = new EditText(owner);
        field.setContentDescription(title);
        field.setInputType(type);
        field.setSingleLine(true);
        field.setSaveEnabled(false);
        field.setMinHeight(dp(48));
        field.setFilters(new InputFilter[]{ new InputFilter.LengthFilter(limit) });
        field.setImeOptions(EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        field.setTextDirection(View.TEXT_DIRECTION_LTR);
        panel.addView(field);
        return field;
    }

    private void open() {
        if (!active.get() || owner.isFinishing() || owner.isDestroyed() || !owner.getWindow().getDecorView().isShown()) { finish(null); return; }
        try {
            owner.getApplication().registerActivityLifecycleCallbacks(this);
            Locale locale = owner.getResources().getConfiguration().getLocales().get(0);
            lang = switch (locale.getLanguage()) {
                case "zh" -> "Hant".equals(locale.getScript()) || "TW".equals(locale.getCountry())
                        || "HK".equals(locale.getCountry()) ? 2 : 1;
                case "ja" -> 3;
                case "ko" -> 4;
                case "es" -> 5;
                case "fr" -> 6;
                default -> 0;
            };
            ScrollView scroll = new ScrollView(owner);
            scroll.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
            scroll.setSaveEnabled(false);
            LinearLayout panel = new LinearLayout(owner);
            panel.setOrientation(LinearLayout.VERTICAL);
            panel.setPadding(dp(22), dp(6), dp(22), dp(8));
            scroll.addView(panel);
            AlertDialog.Builder builder = new AlertDialog.Builder(owner)
                    .setTitle("GameGen · OpenCode")
                    .setView(scroll)
                    .setNegativeButton(android.R.string.cancel, (d, which) -> finish(null));
            if ("configure".equals(prompt.getString("step"))) {
                configure(builder, panel);
            } else if ("confirm".equals(prompt.getString("step"))) {
                confirm(builder, panel);
            } else {
                finish(null);
                return;
            }
            dialog = builder.create();
            dialog.setOnCancelListener(d -> finish(null));
            dialog.setOnDismissListener(d -> finish(null));
            dialog.setCanceledOnTouchOutside(false);
            if (dialog.getWindow() == null) { finish(null); return; }
            dialog.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
            dialog.show();
            if ("configure".equals(prompt.getString("step"))) {
                dialog.getButton(AlertDialog.BUTTON_POSITIVE).setEnabled(false);
            }
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setFilterTouchesWhenObscured(true);
        } catch (RuntimeException | JSONException ignored) {
            finish(null);
        }
    }

    private void configure(AlertDialog.Builder builder, LinearLayout panel) {
        label(panel, t("Single HTTPS request. Use a compatible model endpoint. Do not enter a Coding Plan key.",
                "单次 HTTPS 请求。请使用兼容的模型端点，请勿填写 Coding Plan 套餐密钥。",
                "單次 HTTPS 請求。請使用相容的模型端點，請勿填寫 Coding Plan 套餐金鑰。",
                "互換モデルへの HTTPS リクエストは1回です。Coding Plan のキーは入力しないでください。",
                "호환 모델에 HTTPS 요청을 한 번 보냅니다. Coding Plan 키는 입력하지 마세요.",
                "Una petición HTTPS a un modelo compatible. No uses la clave de Coding Plan.",
                "Une requête HTTPS à un modèle compatible. N’utilisez pas la clé Coding Plan."));
        EditText endpoint = field(panel, "HTTPS · /chat/completions",
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI, 2048);
        EditText model = field(panel, t("Model ID","模型 ID","模型 ID","モデル ID","모델 ID","ID del modelo","ID du modèle"),
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS, 256);
        secret = field(panel, t("API key · once","API 密钥 · 仅本次","API 金鑰 · 僅本次","API キー · 今回のみ",
                "API 키 · 이번만","Clave API · un uso","Clé API · usage unique"),
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD, 8192);
        CheckBox owned = new CheckBox(owner);
        owned.setText(t("I manage this endpoint and it has no usage charges",
                "我管理此端点，确认不按用量收费","我管理此端點，確認不按用量收費",
                "自分が管理し従量料金のないサービスです","직접 관리하며 사용량 과금이 없는 서버입니다",
                "Gestiono este servidor sin coste por uso","Je gère ce serveur sans frais à l’usage"));
        owned.setMinHeight(dp(48));
        owned.setFilterTouchesWhenObscured(true);
        panel.addView(owned);
        // 目前付费端点缺少同轮账单确认能力。不能把未结算的账单记为免费或成功。
        builder.setPositiveButton(t("Review","核对","核對","確認","검토","Revisar","Vérifier"), (d,which)->{
            if (!owned.isChecked()) { finish(null); return; }
            try {
                JSONObject cfg = new JSONObject()
                    .put("endpoint",endpoint.getText().toString().trim())
                    .put("model",model.getText().toString().trim())
                    .put("apiKey",secret.getText().toString())
                    .put("maxCalls",1).put("maxOutputTokens",512)
                    .put("currency","CNY").put("selfManagedFree",true)
                    .put("maxCost","").put("inputPricePerMillionTokens","")
                    .put("outputPricePerMillionTokens","");
                finish(cfg.toString().getBytes(StandardCharsets.UTF_8));
            } catch (JSONException ignored) { finish(null); }
        });
        owned.setOnCheckedChangeListener((view, checked)->{
            if (dialog != null) dialog.getButton(AlertDialog.BUTTON_POSITIVE).setEnabled(checked);
        });
    }

    private void confirm(AlertDialog.Builder builder, LinearLayout panel) throws JSONException {
        label(panel,t("Send the text below and the game format rules once. No project files.",
                "仅发送下方文字及关卡格式规则一次，不含工程文件。","僅傳送下方文字及關卡格式規則一次，不含工程檔案。",
                "以下の文章とゲーム形式の規則を1回送信。プロジェクトファイルは含みません。",
                "아래 내용과 게임 형식 규칙을 한 번 전송합니다. 프로젝트 파일은 제외합니다.",
                "Enviar una vez el texto y el formato del juego, sin archivos del proyecto.",
                "Envoyer une fois le texte et les règles du jeu, sans les fichiers du projet."));
        label(panel, prompt.getString("endpoint"));
        label(panel, prompt.getString("model"));
        label(panel, prompt.getString("project")+" · r"+prompt.getString("revision"));
        label(panel, "↑ ≤ "+prompt.getInt("maxInputTokens")+"   ↓ ≤ "+prompt.getInt("maxOutputTokens")+" tokens");
        if (!prompt.getBoolean("selfManagedFree")) throw new JSONException("selfManagedFree");
        label(panel,t("Self-managed","自管服务","自管服務","自己管理","직접 관리","Autogestión","Autogéré"));
        label(panel, prompt.getString("prompt"));
        byte[] hash=prompt.getString("planHash").getBytes(StandardCharsets.UTF_8);
        builder.setPositiveButton(t("Send once","仅发送一次","僅傳送一次","1回送信","한 번 전송","Enviar una vez","Envoyer une fois"),
                (d,which)->finish(hash));
    }

    private void finish(byte[] value) {
        if (!active.compareAndSet(true,false)) return;
        if (!owner.isFinishing() && !owner.isDestroyed()) answer.set(value);
        ready.countDown();
        close();
    }

    private void close() {
        owner.getApplication().unregisterActivityLifecycleCallbacks(this);
        if (secret != null) { secret.setText(""); secret = null; }
        if (dialog != null) {
            dialog.dismiss();
            dialog = null;
        }
    }

    @Override public void onActivityPaused(Activity a) { if(a==owner) finish(null); }
    @Override public void onActivityDestroyed(Activity a) { if(a==owner) finish(null); }
    @Override public void onActivityStopped(Activity a) { if(a==owner) finish(null); }
    @Override public void onActivityCreated(Activity a, Bundle b) {}
    @Override public void onActivityResumed(Activity a) {}
    @Override public void onActivityStarted(Activity a) {}
    @Override public void onActivitySaveInstanceState(Activity a, Bundle b) {}
}
