package org.gamegen.player;

import android.app.Activity;
import android.content.res.AssetManager;
import android.net.Uri;
import android.os.Bundle;
import android.webkit.CookieManager;
import android.webkit.GeolocationPermissions;
import android.webkit.PermissionRequest;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.TextView;
import androidx.webkit.WebViewAssetLoader;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Collections;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** 玩家入口类固定；项目 applicationId 可独立变化。 */
public final class PlayerActivity extends Activity {
    private static final String DOMAIN = "appassets.androidplatform.net";
    private static final String PREFIX = "/assets/game/";
    private static final String ENTRY = "https://" + DOMAIN + PREFIX + "index.html";
    private static final String ASSET_ROOT = "game/";
    private static final Map<String, String> HEADERS;
    static {
        Map<String, String> headers = new HashMap<>();
        headers.put("Cache-Control", "no-store");
        headers.put("X-Content-Type-Options", "nosniff");
        headers.put("Content-Security-Policy", "default-src 'self'; connect-src 'self'; "
                + "script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; "
                + "img-src 'self' data: blob:; media-src 'self' blob:; "
                + "object-src 'none'; base-uri 'none'; frame-src 'none'; form-action 'none'");
        HEADERS = Collections.unmodifiableMap(headers);
    }

    private WebView player;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        try {
            Map<String, String> assets = readInventory(getAssets());
            WebViewAssetLoader loader = new WebViewAssetLoader.Builder()
                    .setDomain(DOMAIN).setHttpAllowed(false)
                    .addPathHandler(PREFIX, path -> readAsset(getAssets(), assets, path))
                    .build();
            player = new WebView(this);
            configure(player);
            player.setWebViewClient(new LocalPage(loader));
            setContentView(player);
            player.loadUrl(ENTRY);
        } catch (IOException | JSONException | RuntimeException exception) {
            fail();
        }
    }

    private static void configure(WebView view) {
        WebView.setWebContentsDebuggingEnabled(false);
        CookieManager.getInstance().setAcceptCookie(false);
        WebSettings settings = view.getSettings();
        // WebView 仅承载 APK 内的 JS/WASM。关闭通过本机文件、网络和新窗取得其他来源。
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setAllowFileAccessFromFileURLs(false);
        settings.setAllowUniversalAccessFromFileURLs(false);
        settings.setBlockNetworkLoads(true);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setJavaScriptCanOpenWindowsAutomatically(false);
        settings.setSupportMultipleWindows(false);
        settings.setSupportZoom(false);
        settings.setBuiltInZoomControls(false);
        CookieManager.getInstance().setAcceptThirdPartyCookies(view, false);
        view.setWebChromeClient(new WebChromeClient() {
            @Override public boolean onShowFileChooser(WebView window, ValueCallback<Uri[]> paths,
                    FileChooserParams args) {
                // 玩家页没有本机文件操作权。关闭选择器请求，避免浏览器等待回调。
                paths.onReceiveValue(null);
                return true;
            }

            @Override public void onPermissionRequest(PermissionRequest request) {
                request.deny();
            }

            @Override public void onGeolocationPermissionsShowPrompt(String origin,
                    GeolocationPermissions.Callback callback) {
                callback.invoke(origin, false, false);
            }
        });
    }

    private static Map<String, String> readInventory(AssetManager assets)
            throws IOException, JSONException {
        final int limit = 1024 * 1024;
        ByteArrayOutputStream data = new ByteArrayOutputStream();
        try (InputStream stream = assets.open(ASSET_ROOT + "file-manifest.json")) {
            byte[] buffer = new byte[8192];
            for (int n; (n = stream.read(buffer)) != -1;) {
                if (n > limit - data.size()) {
                    throw new IOException("asset inventory too large");
                }
                data.write(buffer, 0, n);
            }
        }
        JSONArray entries = new JSONObject(data.toString("UTF-8")).getJSONArray("files");
        Map<String, String> allowed = new HashMap<>();
        for (int i = 0; i < entries.length(); i++) {
            JSONObject entry = entries.getJSONObject(i);
            String path = entry.getString("path");
            String mime = mimeType(path);
            String claimed = entry.getString("mime").split(";", 2)[0];
            if (!safePath(path) || mime == null || !mime.equals(claimed)
                    || allowed.put(path, mime) != null) {
                throw new IOException("invalid asset inventory");
            }
        }
        if (!"text/html".equals(allowed.get("index.html"))) {
            throw new IOException("missing player entry");
        }
        return Collections.unmodifiableMap(allowed);
    }

    private static boolean safePath(String path) {
        if (path.isEmpty() || path.length() > 512) {
            return false;
        }
        for (String part : path.split("/", -1)) {
            if (part.isEmpty() || part.length() > 255 || part.startsWith(".") || part.endsWith(".")
                    || !part.matches("[a-zA-Z0-9_.-]+")) {
                return false;
            }
            String stem = part.split("\\.", 2)[0].toLowerCase(Locale.ROOT);
            if (stem.matches("con|prn|aux|nul|com[0-9]|lpt[0-9]")) {
                return false;
            }
        }
        return true;
    }

    private static String mimeType(String path) {
        int dot = path.lastIndexOf('.');
        if (dot < 0) {
            return null;
        }
        switch (path.substring(dot + 1).toLowerCase(Locale.ROOT)) {
            case "html": return "text/html";
            case "js": return "text/javascript";
            case "json": return "application/json";
            case "wasm": return "application/wasm";
            case "bin": return "application/octet-stream";
            case "txt": return "text/plain";
            case "css": return "text/css";
            case "png": return "image/png";
            case "jpg": case "jpeg": return "image/jpeg";
            case "webp": return "image/webp";
            case "svg": return "image/svg+xml";
            case "ogg": return "audio/ogg";
            case "wav": return "audio/wav";
            case "mp3": return "audio/mpeg";
            default: return null;
        }
    }

    private static WebResourceResponse missing() {
        return new WebResourceResponse("text/plain", "UTF-8", 404, "Not Found",
                HEADERS, new ByteArrayInputStream(new byte[0]));
    }

    private static WebResourceResponse readAsset(AssetManager assets, Map<String, String> allowed, String path) {
        String mime = allowed.get(path);
        if (mime == null) {
            return missing();
        }
        try {
            String charset = (mime.startsWith("text/") || mime.equals("application/json")
                    || mime.equals("image/svg+xml")) ? StandardCharsets.UTF_8.name() : null;
            return new WebResourceResponse(mime, charset, 200, "OK", HEADERS,
                    assets.open(ASSET_ROOT + path, AssetManager.ACCESS_STREAMING));
        } catch (IOException e) {
            return missing();
        }
    }

    private static boolean allowedUri(Uri uri) {
        String path = uri.getEncodedPath();
        return "https".equals(uri.getScheme()) && DOMAIN.equals(uri.getEncodedAuthority())
                && uri.getEncodedQuery() == null && path != null && path.startsWith(PREFIX)
                && safePath(path.substring(PREFIX.length()));
    }

    private final class LocalPage extends WebViewClient {
        private final WebViewAssetLoader loader;
        LocalPage(WebViewAssetLoader loader) {
            this.loader = loader;
        }

        @Override public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            // AndroidX 未命中必须给本地失败响应，WebView 不可发真实网络请求。
            if (!"GET".equals(request.getMethod()) || !allowedUri(request.getUrl())
                    || (request.isForMainFrame() && !ENTRY.equals(request.getUrl().toString()))) {
                return missing();
            }
            WebResourceResponse response = loader.shouldInterceptRequest(request.getUrl());
            return response == null ? missing() : response;
        }

        @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            return !request.isForMainFrame() || !ENTRY.equals(request.getUrl().toString());
        }

        @Override public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
            if (request.isForMainFrame()) {
                fail();
            }
        }

        @Override public void onReceivedHttpError(WebView view, WebResourceRequest request, WebResourceResponse response) {
            if (request.isForMainFrame()) {
                fail();
            }
        }

        @Override public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            fail();
            return true;
        }
    }

    private void fail() {
        WebView failed = player;
        player = null;
        TextView message = new TextView(this);
        message.setText("无法加载本地游戏 / Unable to load the local game");
        message.setGravity(android.view.Gravity.CENTER);
        setContentView(message);
        if (failed != null) {
            failed.destroy();
        }
    }

    @Override protected void onResume() {
        super.onResume();
        if (player != null) {
            player.onResume();
            player.resumeTimers();
        }
    }

    @Override protected void onPause() {
        if (player != null) {
            player.onPause();
            player.pauseTimers();
        }
        super.onPause();
    }

    @Override protected void onDestroy() {
        if (player != null) {
            // 先解除 View 层级，页面不再接受宿主生命周期回调。
            setContentView(new android.widget.FrameLayout(this));
            player.destroy();
            player = null;
        }
        super.onDestroy();
    }
}

