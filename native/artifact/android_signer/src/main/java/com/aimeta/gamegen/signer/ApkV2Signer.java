package com.aimeta.gamegen.signer;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.Signature;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.security.interfaces.RSAPublicKey;
import java.util.Arrays;

/** 单设备开发 APK 的 v2 组装和独立、只读验签。 */
public final class ApkV2Signer {
    public static final int RSA_PKCS1_SHA256 = 0x0103;
    private static final int APK_V2_BLOCK_ID = 0x7109871a;
    private static final int MAX_SIGNING_BLOCK = 1024 * 1024;
    private static final byte[] EMPTY = new byte[0];

    private ApkV2Signer() {}

    public static final class Evidence {
        public final long bytes;
        public final String sha256;
        public final String certificateSha256;
        public final String unsignedSha256;
        public final int algorithm = RSA_PKCS1_SHA256;

        private Evidence(long bytes, byte[] sha256, byte[] certificate, byte[] unsigned) {
            this.bytes = bytes;
            this.sha256 = digestText(sha256);
            this.certificateSha256 = digestText(certificate);
            this.unsignedSha256 = digestText(unsigned);
        }
    }

    // signed 只能是本次私有作业槽中的未占用文件。创建成功后才由本调用持有清理权。
    static Evidence sign(Path unsigned, Path signed, String expectedUnsignedSha256,
                         String expectedCertificateSha256, SignerPort signer)
            throws IOException, GeneralSecurityException {
        byte[] expectedUnsigned = parseDigest(expectedUnsignedSha256);
        byte[] expectedCertificate = parseDigest(expectedCertificateSha256);
        boolean created = false;
        try {
            try (FileChannel input = openRead(unsigned)) {
                ApkSections zip = ApkSections.locate(input);
                if (zip.containsSigningBlock(input)) throw failure("APK_ALREADY_SIGNED");
                requireEqual(expectedUnsigned, zip.unsignedDigest(input, zip.central),
                        "APK_UNSIGNED_INPUT_MISMATCH");
                byte[] contentDigest = zip.signingDigest(input, zip.central);
                try (FileChannel output = FileChannel.open(signed, StandardOpenOption.CREATE_NEW,
                        StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS)) {
                    created = true;
                    // 排他占位在签名之前。存在同名文件时直接拒绝，避免给旧作业重新签名。
                    byte[] block = createBlock(contentDigest, expectedCertificate, signer);
                    if (zip.size + block.length > ApkSections.MAX_APK_BYTES) throw failure("APK_SIZE_LIMIT");
                    ApkSections.copy(input, output, 0, zip.central);
                    ApkSections.write(output, ByteBuffer.wrap(block));
                    ApkSections.copy(input, output, zip.central, zip.eocdOffset - zip.central);
                    ApkSections.write(output, ByteBuffer.wrap(zip.eocdAt(zip.central + block.length)));
                    output.force(true);
                }
            }
            return verify(signed, expectedCertificateSha256, expectedUnsignedSha256);
        } catch (IOException | GeneralSecurityException | RuntimeException error) {
            if (created) {
                try {
                    Files.deleteIfExists(signed);
                } catch (IOException cleanup) {
                    error.addSuppressed(cleanup);
                }
            }
            throw error;
        }
    }

    private static byte[] createBlock(byte[] contentDigest, byte[] expectedCertificate, SignerPort signer)
            throws GeneralSecurityException {
        byte[] der = signer.publicCertificate();
        if (der == null || der.length > 65536) throw failure("APK_CERTIFICATE_INVALID");
        requireEqual(expectedCertificate, ApkSections.sha256().digest(der), "APK_CERTIFICATE_CHANGED");
        X509Certificate certificate = parseCertificate(der);
        byte[] signedData = concat(lengthPrefixed(lengthPrefixed(algorithmRecord(contentDigest))),
                lengthPrefixed(lengthPrefixed(der)), lengthPrefixed(EMPTY));
        byte[] signature = signer.signDigest(signedData.clone(), ApkSections.sha256().digest(signedData));
        verifySignature(certificate, signedData, signature);
        byte[] sequence = lengthPrefixed(lengthPrefixed(concat(lengthPrefixed(signedData),
                lengthPrefixed(lengthPrefixed(algorithmRecord(signature))),
                lengthPrefixed(certificate.getPublicKey().getEncoded()))));
        long size = 8L + 4 + sequence.length + 8 + ApkSections.MAGIC.length;
        return ByteBuffer.allocate((int) size + 8).order(ByteOrder.LITTLE_ENDIAN)
                .putLong(size).putLong(4L + sequence.length).putInt(APK_V2_BLOCK_ID).put(sequence)
                .putLong(size).put(ApkSections.MAGIC).array();
    }

    /** 公钥独立从签后字节恢复。expectedCertificate 和 expectedUnsigned 均取本次受信计划。 */
    public static Evidence verify(Path signed, String expectedCertificate, String expectedUnsigned)
            throws IOException, GeneralSecurityException {
        try (FileChannel file = openRead(signed)) {
            ApkSections zip = ApkSections.locate(file);
            long position = signingBlockStart(file, zip);
            ByteBuffer signedData = readV2Block(file, zip, position);
            byte[] data = bytes(field(signedData, 256 * 1024));
            ByteBuffer signatures = field(signedData, 65536);
            byte[] signature = readAlgorithm(signatures, 4096);
            empty(signatures);
            byte[] publicKey = bytes(field(signedData, 65536));
            empty(signedData);

            ByteBuffer dataReader = ApkSections.little(data);
            ByteBuffer digests = field(dataReader, 65536);
            byte[] declaredDigest = readAlgorithm(digests, 32);
            empty(digests);
            ByteBuffer certificates = field(dataReader, 65536);
            byte[] certificateBytes = bytes(field(certificates, 65536));
            empty(certificates);
            empty(field(dataReader, 65536)); // 首开发组合无证书轮换或其他附加属性。
            empty(dataReader);
            X509Certificate certificate = parseCertificate(certificateBytes);
            byte[] certificateDigest = ApkSections.sha256().digest(certificateBytes);
            requireEqual(parseDigest(expectedCertificate), certificateDigest, "APK_CERTIFICATE_CHANGED");
            requireEqual(certificate.getPublicKey().getEncoded(), publicKey, "APK_PUBLIC_KEY_MISMATCH");
            verifySignature(certificate, data, signature);
            requireEqual(declaredDigest, zip.signingDigest(file, position), "APK_CONTENT_DIGEST_MISMATCH");
            byte[] rawUnsigned = zip.unsignedDigest(file, position);
            requireEqual(parseDigest(expectedUnsigned), rawUnsigned, "APK_UNSIGNED_INPUT_MISMATCH");
            byte[] signedHash = ApkSections.fileDigest(file);
            if (file.size() != zip.size) throw failure("APK_CONTENT_CHANGED");
            return new Evidence(zip.size, signedHash, certificateDigest, rawUnsigned);
        }
    }

    private static long signingBlockStart(FileChannel file, ApkSections zip)
            throws IOException, GeneralSecurityException {
        if (!zip.containsSigningBlock(file)) throw failure("APK_V2_MISSING");
        long length = ApkSections.little(ApkSections.read(file, zip.central - 24, 8)).getLong();
        if (length < 36 || length >= MAX_SIGNING_BLOCK || length > zip.central - 8) {
            throw failure("APK_V2_INVALID");
        }
        long start = zip.central - length - 8;
        if (ApkSections.little(ApkSections.read(file, start, 8)).getLong() != length) {
            throw failure("APK_V2_INVALID");
        }
        return start;
    }

    private static ByteBuffer readV2Block(FileChannel file, ApkSections zip, long position)
            throws IOException, GeneralSecurityException {
        int count = (int) (zip.central - position - 32);
        ByteBuffer payload = ApkSections.little(ApkSections.read(file, position + 8, count));
        if (payload.remaining() < 12) throw failure("APK_V2_INVALID");
        long pairLength = payload.getLong();
        if (pairLength != payload.remaining() || payload.getInt() != APK_V2_BLOCK_ID) {
            throw failure("APK_V2_INVALID");
        }
        ByteBuffer signers = field(payload, MAX_SIGNING_BLOCK);
        ByteBuffer signer = field(signers, MAX_SIGNING_BLOCK);
        empty(signers);
        empty(payload);
        return signer;
    }

    private static X509Certificate parseCertificate(byte[] der) throws GeneralSecurityException {
        X509Certificate parsed = (X509Certificate) CertificateFactory.getInstance("X.509")
                .generateCertificate(new ByteArrayInputStream(der));
        if (!Arrays.equals(parsed.getEncoded(), der) || !(parsed.getPublicKey() instanceof RSAPublicKey)) {
            throw failure("APK_CERTIFICATE_INVALID");
        }
        int modulus = ((RSAPublicKey) parsed.getPublicKey()).getModulus().bitLength();
        if (modulus < 2048 || modulus > 8192) throw failure("APK_CERTIFICATE_INVALID");
        return parsed;
    }

    private static void verifySignature(X509Certificate certificate, byte[] data, byte[] signature)
            throws GeneralSecurityException {
        if (signature == null || signature.length == 0 || signature.length > 1024) {
            throw failure("APK_SIGNATURE_INVALID");
        }
        Signature verify = Signature.getInstance("SHA256withRSA");
        verify.initVerify(certificate.getPublicKey());
        verify.update(data);
        if (!verify.verify(signature)) throw failure("APK_SIGNATURE_INVALID");
    }

    private static byte[] algorithmRecord(byte[] data) {
        return concat(ApkSections.littleInt(RSA_PKCS1_SHA256), lengthPrefixed(data));
    }

    private static byte[] readAlgorithm(ByteBuffer sequence, int limit) throws GeneralSecurityException {
        ByteBuffer record = field(sequence, limit + 8);
        if (record.remaining() < 8 || record.getInt() != RSA_PKCS1_SHA256) {
            throw failure("APK_ALGORITHM_UNSUPPORTED");
        }
        byte[] data = bytes(field(record, limit));
        empty(record);
        return data;
    }

    private static ByteBuffer field(ByteBuffer source, int limit) throws GeneralSecurityException {
        if (source.remaining() < 4) throw failure("APK_V2_INVALID");
        int length = source.getInt();
        if (length < 0 || length > limit || length > source.remaining()) throw failure("APK_V2_INVALID");
        ByteBuffer copy = source.slice().order(ByteOrder.LITTLE_ENDIAN);
        ((java.nio.Buffer) copy).limit(length);
        ((java.nio.Buffer) source).position(source.position() + length);
        return copy;
    }

    private static void empty(ByteBuffer data) throws GeneralSecurityException {
        if (data.hasRemaining()) throw failure("APK_V2_INVALID");
    }

    private static byte[] bytes(ByteBuffer input) {
        byte[] value = new byte[input.remaining()];
        input.get(value);
        return value;
    }

    private static byte[] lengthPrefixed(byte[] bytes) {
        return concat(ApkSections.littleInt(bytes.length), bytes);
    }

    private static byte[] concat(byte[]... fields) {
        int size = 0;
        for (byte[] field : fields) size = Math.addExact(size, field.length);
        ByteBuffer output = ByteBuffer.allocate(size);
        for (byte[] field : fields) output.put(field);
        return output.array();
    }

    private static FileChannel openRead(Path path) throws IOException {
        if (!path.isAbsolute() || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) {
            throw new IOException("APK_SLOT_INVALID");
        }
        return FileChannel.open(path, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS);
    }

    static byte[] parseDigest(String text) throws GeneralSecurityException {
        if (text == null || !text.matches("sha256:[0-9a-f]{64}")) throw failure("APK_HASH_INVALID");
        byte[] digest = new byte[32];
        for (int at = 0; at < digest.length; ++at) {
            digest[at] = (byte) Integer.parseInt(text.substring(7 + at * 2, 9 + at * 2), 16);
        }
        return digest;
    }

    static String digestText(byte[] digest) {
        char[] digits = "0123456789abcdef".toCharArray();
        StringBuilder text = new StringBuilder("sha256:");
        for (byte value : digest) text.append(digits[(value & 0xff) >>> 4]).append(digits[value & 15]);
        return text.toString();
    }

    private static void requireEqual(byte[] expected, byte[] actual, String code)
            throws GeneralSecurityException {
        if (!MessageDigest.isEqual(expected, actual)) throw failure(code);
    }

    static GeneralSecurityException failure(String code) {
        return new GeneralSecurityException(code);
    }
}
