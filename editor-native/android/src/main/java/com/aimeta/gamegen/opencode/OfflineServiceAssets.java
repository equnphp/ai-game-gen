package com.aimeta.gamegen.opencode;

import android.content.Context;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;

/** 从签名 APK 实物重建安装身份；请求不能提供替代路径、摘要或组件。 */
public final class OfflineServiceAssets {
    public static final String OPENAPI_SHA = "sha256:05be7298de072704de1b1d1b7140dab4c42c51cc96be5493b97f576de82c677e";
    public static final String AIDL_SHA = "sha256:7cd706351f37f56ca8813e49a27c0cf028441ff1cdad9265e7723478a7e0afad";
    public static final String SERVICE_CLASS = "com.aimeta.gamegen.opencode.OfflineSessionService";
    private static final String PACKAGE = "com.aimeta.gamegen";
    private static final String COMMIT = "cc50b778eb1dfb909b667af0d08d26ba88e8e529";
    private static final int MAX_JSON = 1024 * 1024;
    private static final int MAX_BUNDLE = 32 * 1024 * 1024;
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";

    public final Map<String, Object> installation;
    public final Map<String, Object> closure;
    public final Map<String, Object> installed;
    public final Map<String, Object> binding;
    public final String closureHash;
    public final String migrationsHash;

    private OfflineServiceAssets(Map<String, Object> installation, Map<String, Object> closure,
            String closureHash, String migrationsHash) throws IOException {
        this.installation = installation;
        this.closure = closure;
        this.installed = map(installation.get("installed"));
        this.binding = map(installed.get("binding"));
        this.closureHash = closureHash;
        this.migrationsHash = migrationsHash;
    }

    public static OfflineServiceAssets load(Context context) throws IOException {
        Map<String, Object> installation = readAsset(context, "installation.json");
        Map<String, Object> closure = readAsset(context, "closure.json");
        Map<String, Object> migrations = readAsset(context, "migrations.json");
        keys(installation, "format", "channel", "runtimeFilename", "installed", "technical");
        keys(closure, "format", "abi", "minSdk", "upstreamCommit", "opencodeArchiveHash", "sourceBunLockHash",
                "bunVersion", "bunArchiveHash", "workerSchemaHash", "openApiHash", "bunPie", "bootstrap",
                "workerBundle", "bundleReceipt", "offlinePackagesReceipt", "nativeLoadClosure", "migrationManifest",
                "licenseManifest", "runtimeBuild");
        Map<String, Object> installed = map(installation.get("installed"));
        Map<String, Object> binding = map(installed.get("binding"));
        Map<String, Object> technical = map(installation.get("technical"));
        keys(installed, "schema", "deployment", "packageName", "serviceClass", "signerSha256",
                "runtimeArtifactSha256", "binding");
        keys(binding, "componentId", "generation", "runtimeBuild", "aidlSha256", "openApiSha256");
        keys(technical, "policyHash", "closureHash", "migrationsHash");
        require("gg-android-opencode-service-install/1".equals(installation.get("format"))
                && "development".equals(installation.get("channel"))
                && "libgg_opencode_bun.so".equals(installation.get("runtimeFilename"))
                && "gg-android-opencode-pie-closure/1".equals(closure.get("format"))
                && "arm64-v8a".equals(closure.get("abi")) && Long.valueOf(28).equals(closure.get("minSdk"))
                && COMMIT.equals(closure.get("upstreamCommit")) && "1.4.5".equals(closure.get("bunVersion"))
                && OPENAPI_SHA.equals(closure.get("openApiHash")), INVALID);
        require("gg-android-opencode-installed-binding/1".equals(installed.get("schema"))
                && "preinstalled".equals(installed.get("deployment")) && PACKAGE.equals(installed.get("packageName"))
                && PACKAGE.equals(context.getPackageName()) && SERVICE_CLASS.equals(installed.get("serviceClass"))
                && "opencode".equals(binding.get("componentId")) && AIDL_SHA.equals(binding.get("aidlSha256"))
                && OPENAPI_SHA.equals(binding.get("openApiSha256")), MISMATCH);
        String build = text(binding, "runtimeBuild");
        require(build.matches("gg-oc-ap-1-[0-9a-f]{64}") && build.equals(closure.get("runtimeBuild"))
                && text(binding, "generation").matches("[0-9a-f]{64}"), MISMATCH);
        String closureHash = OfflineWorkerSession.digest(canonicalBytes(closure));
        String migrationsHash = OfflineWorkerSession.digest(canonicalBytes(migrations));
        require(closureHash.equals(technical.get("closureHash")) && migrationsHash.equals(technical.get("migrationsHash"))
                && OfflineWorkerSession.digest(asset(context, "store-policy.json", MAX_JSON)).equals(technical.get("policyHash")), MISMATCH);
        Map<String, Object> bunPie = map(closure.get("bunPie"));
        require(text(installed, "runtimeArtifactSha256").equals(bunPie.get("sha256"))
                && text(installed, "signerSha256").matches("sha256:[0-9a-f]{64}"), MISMATCH);
        OfflineServiceAssets assets = new OfflineServiceAssets(installation, closure, closureHash, migrationsHash);
        assets.verifySignature(context);
        assets.verifyAssets(context);
        return assets;
    }

    /** 调用者必须是本签名包；isolated UID 不进入持久身份。 */
    public void verifyCaller(Context context, int uid) throws IOException {
        String[] packages = context.getPackageManager().getPackagesForUid(uid);
        require(packages != null && Arrays.asList(packages).contains(PACKAGE), MISMATCH);
        verifySignature(context);
    }

    private void verifySignature(Context context) throws IOException {
        try {
            PackageInfo info = context.getPackageManager().getPackageInfo(context.getPackageName(), PackageManager.GET_SIGNATURES);
            Signature[] signatures = info.signatures;
            require(signatures != null && signatures.length == 1, MISMATCH);
            require(text(installed, "signerSha256").equals(OfflineWorkerSession.digest(signatures[0].toByteArray())), MISMATCH);
        } catch (PackageManager.NameNotFoundException error) {
            throw new IOException(MISMATCH, error);
        }
    }

    private void verifyAssets(Context context) throws IOException {
        identity(context, "bootstrap.cjs", map(closure.get("bootstrap")));
        identity(context, "migrations.json", map(closure.get("migrationManifest")));
        byte[] bundle = asset(context, "runtime.cjs", MAX_BUNDLE);
        Map<String, Object> expected = map(closure.get("workerBundle"));
        require(bundle.length == number(expected, "bytes")
                && OfflineWorkerSession.digest(bundle).equals(expected.get("sha256")), MISMATCH);
    }

    public OfflineWorkerSession startWorker(Context context, String principal, String project, String store,
            String epoch, long deadline) throws IOException {
        byte[] bundle = asset(context, "runtime.cjs", MAX_BUNDLE);
        String bindingHash = bindingHash(principal, project, store);
        return OfflineWorkerSession.start(context, text(installed, "runtimeArtifactSha256"),
                text(map(closure.get("bootstrap")), "sha256"), bundle, text(binding, "runtimeBuild"), closureHash,
                bindingHash, epoch, deadline);
    }

    public String stableBinding(String principal, String project, String store) {
        return OfflineWorkerSession.canonical(Arrays.asList("gg-opencode-android-store/1",
                principal, project, store, binding.get("componentId"), binding.get("generation"), binding.get("runtimeBuild")));
    }

    public String migrationsHash() {
        return migrationsHash;
    }

    public String bindingHash(String principal, String project, String store) throws IOException {
        return OfflineWorkerSession.digest(stableBinding(principal, project, store).getBytes(StandardCharsets.UTF_8));
    }

    public Map<String, Object> dbBinding(String principal, String project, String store) {
        Map<String, Object> value = new LinkedHashMap<>();
        value.put("localPrincipalId", principal);
        value.put("projectId", project);
        value.put("serviceStoreId", store);
        value.put("componentId", binding.get("componentId"));
        value.put("generation", binding.get("generation"));
        value.put("runtimeBuild", binding.get("runtimeBuild"));
        return value;
    }

    private static void identity(Context context, String name, Map<String, Object> expected) throws IOException {
        byte[] raw = asset(context, name, MAX_JSON);
        require(raw.length == number(expected, "bytes")
                && OfflineWorkerSession.digest(raw).equals(expected.get("sha256")), MISMATCH);
    }

    private static byte[] asset(Context context, String name, int limit) throws IOException {
        ByteArrayOutputStream output = new ByteArrayOutputStream();
        try (InputStream input = context.getAssets().open("opencode/" + name)) {
            byte[] buffer = new byte[8192];
            for (int count; (count = input.read(buffer)) > 0; ) {
                if (output.size() + count > limit) throw new IOException(MISMATCH);
                output.write(buffer, 0, count);
            }
        }
        if (output.size() == 0) throw new IOException(MISMATCH);
        return output.toByteArray();
    }

    private static Map<String, Object> readAsset(Context context, String name) throws IOException {
        return OfflineWorkerSession.readObject(asset(context, name, MAX_JSON));
    }

    private static byte[] canonicalBytes(Object value) { return OfflineWorkerSession.canonical(value).getBytes(StandardCharsets.UTF_8); }
    private static long number(Map<String, Object> value, String key) throws IOException {
        Object raw = value.get(key);
        if (!(raw instanceof Long)) throw new IOException(INVALID);
        return (Long) raw;
    }
    private static String text(Map<String, Object> value, String key) throws IOException {
        Object raw = value.get(key);
        if (!(raw instanceof String)) throw new IOException(INVALID);
        return (String) raw;
    }
    private static Map<String, Object> map(Object value) throws IOException {
        if (!(value instanceof Map<?, ?>)) throw new IOException(INVALID);
        Map<String, Object> result = new LinkedHashMap<>();
        for (Map.Entry<?, ?> entry : ((Map<?, ?>) value).entrySet()) {
            if (!(entry.getKey() instanceof String key)) throw new IOException(INVALID);
            result.put(key, entry.getValue());
        }
        return result;
    }
    private static void keys(Map<String, Object> value, String... names) throws IOException {
        require(value.keySet().equals(new java.util.HashSet<>(Arrays.asList(names))), INVALID);
    }
    private static void require(boolean condition, String code) throws IOException { if (!condition) throw new IOException(code); }
}
