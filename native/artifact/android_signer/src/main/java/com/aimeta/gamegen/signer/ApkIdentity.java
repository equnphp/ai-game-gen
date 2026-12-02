package com.aimeta.gamegen.signer;

import java.security.GeneralSecurityException;

/** 固定 APK 配置的应用标识与版本。不用展示版本代替系统升级排序。 */
public final class ApkIdentity {
    public final String applicationId;
    public final int versionCode;
    public final String versionName;

    public ApkIdentity(String applicationId, long versionCode, String versionName)
            throws GeneralSecurityException {
        if (applicationId == null || applicationId.length() > 255
                || !applicationId.matches("[A-Za-z][A-Za-z0-9_]*(?:\\.[A-Za-z][A-Za-z0-9_]*)+")) {
            throw ApkV2Signer.failure("APK_APPLICATION_ID_INVALID");
        }
        if (versionCode < 1 || versionCode > Integer.MAX_VALUE || versionName == null
                || versionName.trim().isEmpty() || versionName.indexOf('\0') >= 0) {
            throw ApkV2Signer.failure("APK_VERSION_INVALID");
        }
        this.applicationId = applicationId;
        this.versionCode = (int) versionCode;
        this.versionName = versionName;
    }

    void requireSame(ApkIdentity expected) throws GeneralSecurityException {
        if (!applicationId.equals(expected.applicationId)) throw ApkV2Signer.failure("APK_APPLICATION_ID_MISMATCH");
        if (versionCode != expected.versionCode || !versionName.equals(expected.versionName)) {
            throw ApkV2Signer.failure("APK_VERSION_MISMATCH");
        }
    }

    /** 可信的既有安装或已交付回执。调用方只接受已验证来源。 */
    public static final class Baseline {
        public final ApkIdentity identity;
        public final String certificateSha256;

        public Baseline(ApkIdentity identity, String certificateSha256) throws GeneralSecurityException {
            if (identity == null) throw ApkV2Signer.failure("APK_UPGRADE_BASELINE_REQUIRED");
            ApkV2Signer.parseDigest(certificateSha256);
            this.identity = identity;
            this.certificateSha256 = certificateSha256;
        }
    }

    public void requireUpgradeFrom(Baseline previous, String selectedCertificateSha256)
            throws GeneralSecurityException {
        if (previous == null) throw ApkV2Signer.failure("APK_UPGRADE_BASELINE_REQUIRED");
        ApkV2Signer.parseDigest(selectedCertificateSha256);
        if (!applicationId.equals(previous.identity.applicationId)) {
            throw ApkV2Signer.failure("APK_UPGRADE_APPLICATION_ID_MISMATCH");
        }
        if (!selectedCertificateSha256.equals(previous.certificateSha256)) {
            throw ApkV2Signer.failure("APK_UPGRADE_CERTIFICATE_MISMATCH");
        }
        if (versionCode <= previous.identity.versionCode) {
            throw ApkV2Signer.failure("APK_UPGRADE_VERSION_NOT_GREATER");
        }
    }
}
