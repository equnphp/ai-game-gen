package com.aimeta.gamegen;

import android.content.Intent;
import android.os.Bundle;
import androidx.activity.OnBackPressedCallback;

import com.google.androidgamesdk.GameActivity;

// 使用锁定版本的原生 Activity 生命周期。Rust 负责编辑器入口和 Core 加载。
public final class GameGenActivity extends GameActivity {
    private final AssetDocuments docs = new AssetDocuments(this);
    private static native void editorBack();

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        // 系统返回沿当前编辑页退出，未保存内容与正在提交的请求由 Rust 统一判定。
        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override public void handleOnBackPressed() { editorBack(); }
        });
    }

    // JNI 按请求 ID 与 SAF 交接，Activity 仅转发本机文档选择状态。
    public String beginSelection(String requestId) {
        return docs.beginSelection(requestId);
    }

    public String pollSelection(String requestId) {
        return docs.pollSelection(requestId);
    }

    public void releaseSelection(String requestId) {
        docs.releaseSelection(requestId);
    }

    public String signingIdentity(String operation) {
        return LocalSigningIdentity.invoke(getApplicationContext(), operation);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (!docs.result(requestCode, resultCode, data)) {
            super.onActivityResult(requestCode, resultCode, data);
        }
    }

    @Override
    protected void onDestroy() {
        try {
            docs.close();
        } finally {
            super.onDestroy();
        }
    }
}
