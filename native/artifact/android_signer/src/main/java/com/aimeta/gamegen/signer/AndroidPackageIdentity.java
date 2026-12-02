package com.aimeta.gamegen.signer;

import android.content.pm.ActivityInfo;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.content.res.Resources;
import android.os.Build;

import java.nio.file.Path;
import java.security.GeneralSecurityException;

/** 由 Android 自身读取二进制 Manifest、resources.arsc、证书和可见的既有安装。 */
public final class AndroidPackageIdentity {
    private static final String PLAYER = "org.gamegen.player.PlayerActivity";
    private static final int MIN_SDK = 26;
    private static final int TARGET_SDK = 36;

    private AndroidPackageIdentity() {}

    @SuppressWarnings("deprecation")
    private static int signatureFlags() {
        return Build.VERSION.SDK_INT >= 28
                ? PackageManager.GET_SIGNING_CERTIFICATES : PackageManager.GET_SIGNATURES;
    }

    @SuppressWarnings("deprecation")
    private static ApkIdentity identity(PackageInfo record) throws GeneralSecurityException {
        long code = Build.VERSION.SDK_INT >= 28 ? record.getLongVersionCode() : record.versionCode;
        return new ApkIdentity(record.packageName, code, record.versionName);
    }

    @SuppressWarnings("deprecation")
    private static String currentCertificate(PackageInfo record) throws GeneralSecurityException {
        Signature[] signers;
        if (Build.VERSION.SDK_INT >= 28) {
            if (record.signingInfo == null || record.signingInfo.hasMultipleSigners()) {
                throw ApkV2Signer.failure("APK_SIGNER_SET_INVALID");
            }
            signers = record.signingInfo.getApkContentsSigners();
        } else {
            // API 26/27 的 PackageManager 已识别 v2，只能由旧字段取得当前证书。
            signers = record.signatures;
        }
        if (signers == null || signers.length != 1) throw ApkV2Signer.failure("APK_SIGNER_SET_INVALID");
        return ApkV2Signer.digestText(ApkSections.sha256().digest(signers[0].toByteArray()));
    }

    public static ApkIdentity.Baseline readVisibleInstallation(PackageManager manager, String packageId)
            throws GeneralSecurityException {
        try {
            PackageInfo record = manager.getPackageInfo(packageId, signatureFlags());
            ApkIdentity previous = identity(record);
            if (!previous.applicationId.equals(packageId)) {
                throw ApkV2Signer.failure("APK_UPGRADE_APPLICATION_ID_MISMATCH");
            }
            return new ApkIdentity.Baseline(previous, currentCertificate(record));
        } catch (PackageManager.NameNotFoundException error) {
            // Android 包可见性可能限制查询。没有可信返回时不允许把它当成升级基线。
            throw ApkV2Signer.failure("APK_UPGRADE_BASELINE_UNAVAILABLE");
        }
    }

    static void verifyArchive(PackageManager manager, Path apk, ApkIdentity expected, String label,
                              String certificate) throws GeneralSecurityException {
        int flags = PackageManager.GET_ACTIVITIES | PackageManager.GET_PERMISSIONS;
        if (certificate != null) flags |= signatureFlags();
        String path = apk.toString();
        PackageInfo record = manager.getPackageArchiveInfo(path, flags);
        if (record == null || record.applicationInfo == null) throw ApkV2Signer.failure("APK_MANIFEST_INVALID");
        identity(record).requireSame(expected);
        ApplicationInfo app = record.applicationInfo;
        if (app.minSdkVersion != MIN_SDK || app.targetSdkVersion != TARGET_SDK
                || (record.requestedPermissions != null && record.requestedPermissions.length != 0)) {
            throw ApkV2Signer.failure("APK_PLAYER_POLICY_MISMATCH");
        }
        verifyPlayerActivity(record.activities);
        if (certificate != null && !currentCertificate(record).equals(certificate)) {
            throw ApkV2Signer.failure("APK_CERTIFICATE_CHANGED");
        }
        // 只读取本次私有 APK，不从同包名的已安装游戏取得资源。
        app.sourceDir = path;
        app.publicSourceDir = path;
        verifyResources(manager, app, label);
    }

    private static void verifyPlayerActivity(ActivityInfo[] activities) throws GeneralSecurityException {
        if (activities == null || activities.length != 1 || !PLAYER.equals(activities[0].name)
                || !activities[0].exported) {
            throw ApkV2Signer.failure("APK_PLAYER_ACTIVITY_INVALID");
        }
    }

    private static void verifyResources(PackageManager manager, ApplicationInfo app, String expectedLabel)
            throws GeneralSecurityException {
        try {
            Resources resources = manager.getResourcesForApplication(app);
            if (app.labelRes == 0 || app.icon == 0 || !resources.getString(app.labelRes).equals(expectedLabel)
                    || !resources.getResourceTypeName(app.icon).equals("mipmap")
                    || resources.getDrawable(app.icon, null) == null) {
                throw ApkV2Signer.failure("APK_RESOURCES_MISMATCH");
            }
        } catch (PackageManager.NameNotFoundException | Resources.NotFoundException error) {
            throw ApkV2Signer.failure("APK_RESOURCES_INVALID");
        }
    }
}
