package com.aimeta.gamegen.signer;

import android.content.Context;
import java.io.IOException;
import java.nio.file.Path;
import java.security.GeneralSecurityException;

/** 对已有签后 APK 执行只读校验，不创建身份也不修改文件。 */
public final class ApkReadOnlyVerifier {
    private ApkReadOnlyVerifier() {}

    public static ApkV2Signer.Evidence verify(Context context, Path apk, ApkIdentity identity, String label,
                                              String certificate, String unsignedSha256)
            throws IOException, GeneralSecurityException {
        ApkV2Signer.Evidence proof = ApkV2Signer.verify(apk, certificate, unsignedSha256);
        ApkArchive.verify(apk);
        AndroidPackageIdentity.verifyArchive(context.getPackageManager(), apk, identity, label, certificate);
        // 再次只读回核签名内容，避免中途文件变化后仍返回第一次结果。
        ApkV2Signer.Evidence finalProof = ApkV2Signer.verify(apk, certificate, unsignedSha256);
        if (!proof.sha256.equals(finalProof.sha256) || proof.bytes != finalProof.bytes) {
            throw new GeneralSecurityException("APK_CONTENT_CHANGED");
        }
        return finalProof;
    }
}
