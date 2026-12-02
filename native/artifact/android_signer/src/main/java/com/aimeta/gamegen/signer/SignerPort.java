package com.aimeta.gamegen.signer;

import java.security.GeneralSecurityException;

/** 受信设备内的签名端口。内部适配器接收原始 signed-data，并复核预期摘要。 */
interface SignerPort {
    byte[] publicCertificate() throws GeneralSecurityException;
    byte[] signDigest(byte[] signedData, byte[] expectedSha256) throws GeneralSecurityException;
}
