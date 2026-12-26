package com.aimeta.gamegen;

import android.graphics.Color;
import android.os.Bundle;
import android.view.View;

import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.core.view.WindowInsetsControllerCompat;
import com.google.androidgamesdk.GameActivity;

/** 单局游戏壳。Rust 的 android_main 仅从本包 assets/fps-level.json 初始化游戏。 */
public final class GameGenActivity extends GameActivity {
    // 即使后台期间没有渲染帧，也要把这次暂停交给原生固定步循环。
    private static native void gamePaused();

    @Override
    protected void onPause() {
        gamePaused();
        super.onPause();
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        // 游戏使用全屏，避开挖孔。入场和焦点恢复时都允许滑动唤出系统导航。
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        View host = findViewById(android.R.id.content);
        host.setBackgroundColor(Color.BLACK);
        host.setKeepScreenOn(true);
        ViewCompat.setOnApplyWindowInsetsListener(host, (view, windowInsets) -> {
            Insets safe = windowInsets.getInsets(WindowInsetsCompat.Type.displayCutout());
            if (view.getPaddingLeft() != safe.left || view.getPaddingTop() != safe.top
                    || view.getPaddingRight() != safe.right || view.getPaddingBottom() != safe.bottom) {
                view.setPadding(safe.left, safe.top, safe.right, safe.bottom);
            }
            return windowInsets;
        });
        ViewCompat.requestApplyInsets(host);
        immersive();
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) immersive();
    }

    private void immersive() {
        WindowInsetsControllerCompat bars =
                WindowCompat.getInsetsController(getWindow(), getWindow().getDecorView());
        bars.setSystemBarsBehavior(WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
        bars.hide(WindowInsetsCompat.Type.systemBars());
    }

    // 共用 Rust 的横屏/退出调用。独立游戏没有编辑器路由，退出关闭本任务。
    public String previewOrientation(String mode) {
        if ("landscape".equals(mode)) return "queued";
        if (!"release".equals(mode)) return "invalid";
        runOnUiThread(() -> {
            if (!isFinishing() && !isDestroyed()) finishAndRemoveTask();
        });
        return "queued";
    }
}
