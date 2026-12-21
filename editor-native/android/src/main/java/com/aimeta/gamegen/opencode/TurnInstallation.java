package com.aimeta.gamegen.opencode;

import android.content.Context;

import com.aimeta.gamegen.opencode.turn.v1.IOpenCodeModelBroker;
import com.aimeta.gamegen.opencode.turn.v1.IOpenCodeTurnSession;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.Map;

import static com.aimeta.gamegen.opencode.OfflineTurnStore.fields;
import static com.aimeta.gamegen.opencode.OfflineWorkerSession.digest;

/** 仅供已核签名与基础安装的 turn-dev 会话使用。旧五方法不要求存在轮次扩展。 */
final class TurnInstallation {
    static final String ACTION = "com.aimeta.gamegen.opencode.action.BIND_TURN_V1";
    private static final String MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";
    private static final int MAX_JSON = 1024 * 1024;

    // 固定发布输入的原字节摘要。不能从待验扩展或 Binder 请求动态决定所信任的协议。
    private static final String TURN_SCHEMA = "sha256:6ae723d2a69d8bb585e5c3737c765e36b9b813712d2c5fd6e857065658272e0e";
    // FPS 顺序为 IOpenCodeTurnSession、IOpenCodeModelBroker、OpenCodeModelReply，中间各一个 NUL。
    private static final String TURN_AIDL = "sha256:eee5864ad56dea2f316c5681acd7587793eb5a70fdcea75bee98ba2e6a74787f";
    // 使用完整 worker-store.schema.json，不能替换为只描述回调的 turn-store.schema.json。
    private static final String SUPPLEMENT_SCHEMA = "sha256:111fdf3a4665c230e4e2566c05d86f122f893ffd3ab7398a3d8b992cb74959ec";
    private static final String SCOPE_SCHEMA = "sha256:884b7cd32f2cbb7f0ac576638b171809304d6f8350abf6e4505c87e5c3f35715";
    private static final String WORKER_SCHEMA = "sha256:a2b8bf60ed2aaa825c9571d8d2150b488ba8664c35f3c584fba926c3d380e4c8";
    private static final String STORE_POLICY = "sha256:df6bcbf72e501e0b4fea78ef8971134e4662b7deaa2350589624dc9713f40cf0";

    private TurnInstallation() {}

    static void verify(Context context, OfflineServiceAssets assets) throws IOException {
        // 扩展独立放在 assets 根下，不能进入基础安装的自引用材料集合。
        byte[] row = readAsset(context, "gamegen-turn-installation.json", 32768);
        Map<String, Object> extension = OfflineTurnStore.decode(row, 32768);
        byte[] base = readAsset(context, "opencode/installation.json", MAX_JSON);
        byte[] policy = readAsset(context, "opencode/store-policy.json", MAX_JSON);
        // 同时核对握手已选中的基础安装和本次重读的原字节。禁止先规范化再计算摘要。
        if (!assets.installation.equals(OfflineTurnStore.decode(base, MAX_JSON))
                || !(assets.installation.get("technical") instanceof Map<?, ?> technical)
                || !STORE_POLICY.equals(technical.get("policyHash"))
                || !STORE_POLICY.equals(digest(policy))
                || !WORKER_SCHEMA.equals(assets.closure.get("workerSchemaHash"))) {
            throw new IOException(MISMATCH);
        }
        // 整个对象严格相等，缺字段、额外字段和错误类型均不能授予轮次能力。
        Map<String, Object> expected = fields(
                "schema", "gg-android-opencode-turn-install/1",
                "installedBindingHash", digest(base),
                "turnSchemaHash", TURN_SCHEMA,
                "turnAidlSha256", TURN_AIDL,
                "supplementSchemaHash", SUPPLEMENT_SCHEMA,
                "scopeSchemaHash", SCOPE_SCHEMA,
                "workerSchemaHash", WORKER_SCHEMA,
                "storePolicyHash", STORE_POLICY,
                "turnAction", ACTION,
                "turnDescriptor", IOpenCodeTurnSession.class.getName(),
                "brokerDescriptor", IOpenCodeModelBroker.class.getName());
        if (!expected.equals(extension)) throw new IOException(MISMATCH);
    }

    private static byte[] readAsset(Context context, String path, int limit) throws IOException {
        try (InputStream in = context.getAssets().open(path)) {
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            for (int n; (n = in.read(buffer)) != -1; ) {
                if (n == 0 || n > limit - output.size()) throw new IOException(MISMATCH);
                output.write(buffer, 0, n);
            }
            if (output.size() == 0) throw new IOException(MISMATCH);
            return output.toByteArray();
        }
    }
}
