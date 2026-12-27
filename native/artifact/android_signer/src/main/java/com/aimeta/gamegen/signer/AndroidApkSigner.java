package com.aimeta.gamegen.signer;

import android.content.Context;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import java.io.InputStream;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipInputStream;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyInfo;
import android.security.keystore.KeyProperties;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.security.GeneralSecurityException;
import java.security.KeyFactory;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.MessageDigest;
import java.security.PrivateKey;
import java.security.Signature;
import java.security.cert.Certificate;
import java.util.Arrays;
import java.util.UUID;
import javax.security.auth.x500.X500Principal;

/** Android 应用私有签名适配。仅持有 AndroidKeyStore 句柄。 */
public final class AndroidApkSigner {
    private static final String KEYSTORE = "AndroidKeyStore";
    private static final String REF_PREFIX = "gg-apk-dev-v1:";
    private static final String ALIAS_PREFIX = "com.aimeta.gamegen.player.local-development.";
    private final PrivateKey key;
    private final byte[] certificate;
    private final Description description;

    public static final class Description {
        public final String certificateSha256;
        public final int algorithm = ApkV2Signer.RSA_PKCS1_SHA256;

        private Description(byte[] certificate) {
            this.certificateSha256 = ApkV2Signer.digestText(ApkSections.sha256().digest(certificate));
        }
    }

    public static final class VerifiedApk {
        public final ApkIdentity identity;
        public final ApkV2Signer.Evidence evidence;

        private VerifiedApk(ApkIdentity identity, ApkV2Signer.Evidence evidence) {
            this.identity = identity;
            this.evidence = evidence;
        }
    }

    private AndroidApkSigner(PrivateKey key, byte[] certificate) {
        this.key = key;
        this.certificate = certificate;
        this.description = new Description(certificate);
    }

    /** 返回将由受信宿主先持久化的原请求标识，不创建密钥。 */
    public static String newDevelopmentCredentialReference() {
        return REF_PREFIX + UUID.randomUUID();
    }

    /** 宿主已获用户确认并持久化提交意图后，只为原标识建立开发密钥。 */
    public static synchronized Description provisionDevelopmentCredentialAfterConfirmation(String reference)
            throws GeneralSecurityException {
        String alias = alias(reference);
        try {
            AndroidApkSigner existing = findExisting(reference);
            if (existing != null) return existing.describe();
            KeyPairGenerator generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_RSA, KEYSTORE);
            generator.initialize(new KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN)
                    .setKeySize(2048)
                    .setDigests(KeyProperties.DIGEST_SHA256)
                    .setSignaturePaddings(KeyProperties.SIGNATURE_PADDING_RSA_PKCS1)
                    .setCertificateSubject(new X500Principal("CN=GameGen Local APK Development"))
                    .build());
            generator.generateKeyPair();
            return openExisting(reference).describe();
        } catch (GeneralSecurityException | RuntimeException error) {
            // Provider 异常可能含设备内部标识，跨边界仅回传稳定码。
            throw ApkV2Signer.failure("APK_CREDENTIAL_CREATION_FAILED");
        }
    }

    /** 只打开用户已授权、设备 overlay 绑定的开发身份。 */
    public static AndroidApkSigner openExisting(String credentialRef) throws GeneralSecurityException {
        AndroidApkSigner existing = findExisting(credentialRef);
        if (existing == null) throw ApkV2Signer.failure("APK_CREDENTIAL_UNAVAILABLE");
        return existing;
    }

    /** 只读恢复原标识。确实不存在时返回 null，无效条目或无法查证时报告失败。 */
    public static AndroidApkSigner findExisting(String credentialRef) throws GeneralSecurityException {
        String alias = alias(credentialRef);
        try {
            KeyStore store = KeyStore.getInstance(KEYSTORE);
            store.load(null);
            if (!store.containsAlias(alias)) return null;
            java.security.Key stored = store.getKey(alias, null);
            Certificate cert = store.getCertificate(alias);
            if (!(stored instanceof PrivateKey) || cert == null
                    || !KeyProperties.KEY_ALGORITHM_RSA.equals(stored.getAlgorithm())) {
                throw ApkV2Signer.failure("APK_CREDENTIAL_UNAVAILABLE");
            }
            PrivateKey handle = (PrivateKey) stored;
            KeyInfo info = KeyFactory.getInstance(KeyProperties.KEY_ALGORITHM_RSA, KEYSTORE)
                    .getKeySpec(handle, KeyInfo.class);
            if (info.getPurposes() != KeyProperties.PURPOSE_SIGN || info.getKeySize() != 2048
                    || !Arrays.equals(info.getDigests(), new String[] {KeyProperties.DIGEST_SHA256})
                    || !Arrays.equals(info.getSignaturePaddings(),
                        new String[] {KeyProperties.SIGNATURE_PADDING_RSA_PKCS1})) {
                throw ApkV2Signer.failure("APK_CREDENTIAL_UNAVAILABLE");
            }
            return new AndroidApkSigner(handle, cert.getEncoded());
        } catch (GeneralSecurityException | IOException | RuntimeException error) {
            throw ApkV2Signer.failure("APK_CREDENTIAL_UNAVAILABLE");
        }
    }

    private static String alias(String reference) throws GeneralSecurityException {
        if (reference == null || !reference.startsWith(REF_PREFIX)) {
            throw ApkV2Signer.failure("APK_CREDENTIAL_REF_INVALID");
        }
        String id = reference.substring(REF_PREFIX.length());
        if (!id.matches("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}")) {
            throw ApkV2Signer.failure("APK_CREDENTIAL_REF_INVALID");
        }
        return ALIAS_PREFIX + id;
    }

    public Description describe() {
        return description;
    }

    public byte[] publicCertificate() {
        return certificate.clone();
    }

    private byte[] signDigest(byte[] signedData, byte[] expectedSha256) throws GeneralSecurityException {
        if (signedData == null || signedData.length == 0 || signedData.length > 256 * 1024
                || expectedSha256 == null || expectedSha256.length != 32
                || !MessageDigest.isEqual(ApkSections.sha256().digest(signedData), expectedSha256)) {
            throw ApkV2Signer.failure("APK_SIGNED_DATA_DIGEST_MISMATCH");
        }
        try {
            Signature signing = Signature.getInstance("SHA256withRSA");
            signing.initSign(key);
            // JCA 做一次 SHA-256。输入为原始 signed-data，不把摘要再交给 SHA256withRSA。
            signing.update(signedData);
            return signing.sign();
        } catch (GeneralSecurityException | RuntimeException error) {
            throw ApkV2Signer.failure("APK_KEYSTORE_SIGN_FAILED");
        }
    }

    public enum Intent { CREATE_OR_REPRODUCE, UPGRADE }

    public VerifiedApk signDevelopment(Context context, Path jobSlot, ApkIdentity identity,
                                       String label, String expectedUnsignedSha256, String expectedCertificateSha256,
                                       Intent intent, ApkIdentity.Baseline upgrade)
            throws IOException, GeneralSecurityException {
        if (intent == Intent.UPGRADE) {
            identity.requireUpgradeFrom(upgrade, expectedCertificateSha256);
        } else if (intent != Intent.CREATE_OR_REPRODUCE || upgrade != null) {
            throw ApkV2Signer.failure("APK_SIGNING_INTENT_INVALID");
        }
        Path slot = privateSlot(context, jobSlot);
        Path unsigned = slot.resolve("unsigned.apk");
        Path signed = slot.resolve("signed.apk");
        if (!description.certificateSha256.equals(expectedCertificateSha256)) {
            throw ApkV2Signer.failure("APK_CERTIFICATE_CHANGED");
        }
        ApkArchive.verify(unsigned);
        AndroidPackageIdentity.verifyArchive(context.getPackageManager(), unsigned, identity, label, null);
        SignerPort local = localPort();
        ApkV2Signer.Evidence signedProof = ApkV2Signer.sign(unsigned, signed, expectedUnsignedSha256,
                expectedCertificateSha256, local);
        try {
            ApkArchive.verify(signed);
            AndroidPackageIdentity.verifyArchive(context.getPackageManager(), signed, identity, label,
                    expectedCertificateSha256);
            ApkV2Signer.Evidence finalProof = ApkV2Signer.verify(signed, expectedCertificateSha256,
                    expectedUnsignedSha256);
            if (!signedProof.sha256.equals(finalProof.sha256)) {
                throw ApkV2Signer.failure("APK_CONTENT_CHANGED");
            }
            return new VerifiedApk(identity, finalProof);
        } catch (GeneralSecurityException | IOException | RuntimeException error) {
            try {
                Files.deleteIfExists(signed);
            } catch (IOException cleanup) {
                error.addSuppressed(cleanup);
            }
            throw error;
        }
    }

    private SignerPort localPort() {
        return new SignerPort() {
            @Override public byte[] publicCertificate() { return AndroidApkSigner.this.publicCertificate(); }

            @Override public byte[] signDigest(byte[] data, byte[] digest) throws GeneralSecurityException {
                return AndroidApkSigner.this.signDigest(data, digest);
            }
        };
    }

    /** 私有原生 3D 玩家只允许同代模板、两份已安装的库和一个受限关卡。旧 Web 玩家校验不变。 */
    public ApkV2Signer.Evidence signFpsDevelopment(Context context, Path jobSlot, String expectedUnsignedSha256,
                                                     byte[] expectedLevelSha256)
            throws IOException, GeneralSecurityException {
        return signNativeDevelopment(context, jobSlot, expectedUnsignedSha256, expectedLevelSha256, false);
    }

    /** 探索包身份由独立签名入口固定，调用方无法指定包名或替换清单来源。 */
    public ApkV2Signer.Evidence signWorldDevelopment(Context context, Path jobSlot, String expectedUnsignedSha256,
                                                    byte[] expectedLevelSha256)
            throws IOException, GeneralSecurityException {
        return signNativeDevelopment(context, jobSlot, expectedUnsignedSha256, expectedLevelSha256, true);
    }

    private ApkV2Signer.Evidence signNativeDevelopment(Context context, Path jobSlot, String expectedUnsignedSha256,
                                                       byte[] expectedLevelSha256, boolean world)
            throws IOException, GeneralSecurityException {
        Path slot = privateSlot(context, jobSlot);
        Path unsigned = slot.resolve("unsigned.apk");
        Path signed = slot.resolve("signed.apk");
        if (expectedLevelSha256 == null || expectedLevelSha256.length != 32
                || !Files.isRegularFile(unsigned, LinkOption.NOFOLLOW_LINKS)
                || Files.size(unsigned) > ApkSections.MAX_APK_BYTES) {
            throw new IOException("FPS_INPUT_INVALID");
        }
        // 不提供任意包签名接口。签名前逐字节摘要核验应用随附的只读模板和原生库。
        verifyNativeMembers(context, unsigned, expectedLevelSha256, world);
        verifyNativePackage(context, unsigned, world);
        ApkV2Signer.Evidence result = ApkV2Signer.sign(unsigned, signed, expectedUnsignedSha256,
                description.certificateSha256, localPort());
        try {
            verifyNativePackage(context, signed, world);
            ApkV2Signer.Evidence verified = ApkV2Signer.verify(signed, description.certificateSha256,
                    expectedUnsignedSha256);
            if (!result.sha256.equals(verified.sha256)) throw ApkV2Signer.failure("APK_CONTENT_CHANGED");
            return verified;
        } catch (IOException | GeneralSecurityException | RuntimeException error) {
            try { Files.deleteIfExists(signed); } catch (IOException cleanup) { error.addSuppressed(cleanup); }
            throw error;
        }
    }

    private static void verifyNativePackage(Context context, Path path, boolean world) throws GeneralSecurityException {
        PackageInfo info = context.getPackageManager().getPackageArchiveInfo(path.toString(),
                PackageManager.GET_ACTIVITIES | PackageManager.GET_PERMISSIONS | PackageManager.GET_SERVICES
                        | PackageManager.GET_RECEIVERS | PackageManager.GET_PROVIDERS);
        if (info == null || !(world ? "com.aimeta.gamegen.world" : "com.aimeta.gamegen.fps").equals(info.packageName)
                || info.applicationInfo == null || info.applicationInfo.minSdkVersion != 26
                || info.applicationInfo.targetSdkVersion != 35
                || (info.requestedPermissions != null && info.requestedPermissions.length != 0)
                || (info.services != null && info.services.length != 0)
                || (info.providers != null && info.providers.length != 0)
                || (info.receivers != null && info.receivers.length != 0)
                || info.activities == null || info.activities.length != 1 || !info.activities[0].exported
                || !"com.aimeta.gamegen.GameGenActivity".equals(info.activities[0].name)
                || info.activities[0].screenOrientation != ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE) {
            throw ApkV2Signer.failure("FPS_PLAYER_POLICY_MISMATCH");
        }
    }

    private static void verifyNativeMembers(Context context, Path apk, byte[] levelSha256, boolean world) throws IOException {
        Map<String, byte[]> allowed = new HashMap<>();
        byte[] buffer = new byte[65536];
        String level = world ? "assets/gamegen/world/world.json" : "assets/fps-level.json";
        try (ZipInputStream template = new ZipInputStream(context.getAssets().open(world ? "world-template.apk" : "fps-template.apk"))) {
            for (ZipEntry item; (item = template.getNextEntry()) != null;) {
                String name = item.getName();
                if (name.startsWith("META-INF/") || name.equals(level)) continue;
                if (name.startsWith("lib/") || (name.startsWith("assets/") && !name.startsWith("assets/licenses/"))
                        || allowed.size() >= 8192 || allowed.put(name, hashStream(template, buffer)) != null) {
                    throw new IOException("FPS_TEMPLATE_INVALID");
                }
            }
        }
        if (!allowed.containsKey("AndroidManifest.xml") || !allowed.containsKey("resources.arsc")
                || !allowed.containsKey("classes.dex")) throw new IOException("FPS_TEMPLATE_INCOMPLETE");
        allowed.put(level, levelSha256.clone());
        Path libs = new java.io.File(context.getApplicationInfo().nativeLibraryDir).toPath();
        for (String lib : new String[]{"libgamegen_editor_native.so", "libc++_shared.so"}) {
            try (InputStream input = Files.newInputStream(libs.resolve(lib), LinkOption.NOFOLLOW_LINKS)) {
                allowed.put("lib/arm64-v8a/" + lib, hashStream(input, buffer));
            }
        }
        try (ZipFile zip = new ZipFile(apk.toFile())) {
            Enumeration<? extends ZipEntry> members = zip.entries();
            while (members.hasMoreElements()) {
                ZipEntry entry = members.nextElement();
                byte[] expected = allowed.remove(entry.getName());
                if (expected == null || entry.getMethod() != ZipEntry.STORED || entry.isDirectory()
                        || (entry.getName().equals(level) && (entry.getSize() <= 0 || entry.getSize() > (world ? 4096 : 1048576)))) {
                    throw new IOException("FPS_ENTRY_INVALID");
                }
                try (InputStream input = zip.getInputStream(entry)) {
                    if (!MessageDigest.isEqual(expected, hashStream(input, buffer))) {
                        throw new IOException("FPS_ENTRY_CHANGED");
                    }
                }
            }
        }
        if (!allowed.isEmpty()) throw new IOException("FPS_ENTRY_MISSING");
    }

    private static byte[] hashStream(InputStream input, byte[] buffer) throws IOException {
        MessageDigest digest = ApkSections.sha256();
        for (int n; (n = input.read(buffer)) != -1;) digest.update(buffer, 0, n);
        return digest.digest();
    }

    private static Path privateSlot(Context context, Path requested) throws IOException {
        Path declared = context.getDataDir().toPath().toAbsolutePath().normalize();
        Path privateData = declared.toRealPath();
        if (!requested.isAbsolute() || !requested.equals(requested.normalize())) {
            throw new IOException("APK_SLOT_INVALID");
        }
        // Android 自己提供的应用数据根可能有平台别名，按原生根归一；根内不接受符号链接。
        Path slot = requested.startsWith(declared) ? privateData.resolve(declared.relativize(requested)) : requested;
        if (!slot.startsWith(privateData) || slot.equals(privateData)) throw new IOException("APK_SLOT_INVALID");
        for (Path component = slot; !component.equals(privateData); component = component.getParent()) {
            if (!Files.isDirectory(component, LinkOption.NOFOLLOW_LINKS)) {
                throw new IOException("APK_SLOT_INVALID");
            }
        }
        return slot;
    }
}
