#ifndef GG_ANDROID_PLAYER_PACKAGE_C_H
#define GG_ANDROID_PLAYER_PACKAGE_C_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* 仅供受管本机宿主；不属于公开 Core/Artifact ABI。 */
#define GG_ANDROID_PLAYER_PRIVATE_ABI_V1 0x00010000u
#define GG_ANDROID_PLAYER_MAX_BYTES UINT64_C(268435456)
#define GG_ANDROID_PLAYER_CHUNK_BYTES 65536u

typedef int32_t gg_apk_status;
enum {
    GG_APK_OK = 0,
    GG_APK_ABI_INVALID = 1,
    GG_APK_ARGUMENT_INVALID = 2,
    GG_APK_MODEL_HASH_MISMATCH = 3,
    GG_APK_MODEL_INVALID = 4,
    GG_APK_INPUT_MISSING = 5,
    GG_APK_INPUT_READ_FAILED = 6,
    GG_APK_INPUT_HASH_MISMATCH = 7,
    GG_APK_INPUT_BUDGET_EXCEEDED = 8,
    GG_APK_OUTPUT_BUDGET_EXCEEDED = 9,
    GG_APK_OUTPUT_WRITE_FAILED = 10,
    GG_APK_CANCELLED = 11,
    GG_APK_ASSEMBLY_FAILED = 12,
    GG_APK_OUT_OF_MEMORY = 13,
    GG_APK_INTERNAL_ERROR = 14
};

typedef uint32_t gg_apk_stage;
enum {
    GG_APK_STAGE_INIT = 0,
    GG_APK_STAGE_MODEL = 1,
    GG_APK_STAGE_READ = 2,
    GG_APK_STAGE_ASSEMBLE = 3,
    GG_APK_STAGE_WRITE = 4,
    GG_APK_STAGE_DONE = 5
};

enum { GG_APK_READ_OK = 0, GG_APK_READ_NOT_FOUND = 1, GG_APK_READ_ERROR = 2 };

/*
 * 读取只能按模型中的逻辑名访问宿主已绑定文件；name 并非 NUL 结尾。
 * 每次写回实际读取数与完整文件长度。短读可继续；未到末尾返回零视为失败。
 * 空文件也调用一次，此时 capacity 为零、buffer 可为空，file_size 必须为零。
 * 不允许回调抛异常、跨越调用栈回退或持有本次传入的指针。
 */
typedef int32_t (*gg_apk_read_fn)(void *context, const char *name, size_t name_bytes,
                                  uint64_t offset, uint8_t *buffer, size_t capacity,
                                  size_t *read_bytes, uint64_t *file_size);

/*
 * 写入本次独占私有槽；始终返回已实际接受的字节数，含失败时已接受的部分。
 * 返回 0 表示成功，其他值表示失败。库不删除或覆盖任何文件。
 */
typedef int32_t (*gg_apk_write_fn)(void *context, const uint8_t *bytes, size_t length,
                                   size_t *accepted_bytes);

/* 非零表示取消。回调只能快速读取取消状态，不得抛异常或重入本接口。 */
typedef int32_t (*gg_apk_cancel_fn)(void *context);

typedef struct gg_apk_callbacks_v1 {
    uint32_t abi_version;
    uint32_t struct_size;
    void *context;
    gg_apk_read_fn read;
    gg_apk_write_fn write;
    gg_apk_cancel_fn cancelled;
} gg_apk_callbacks_v1;

typedef struct gg_apk_request_v1 {
    uint32_t abi_version;
    uint32_t struct_size;
    const uint8_t *model_bytes;
    uint64_t model_length;
    uint8_t model_sha256[32]; /* 原始 SHA-256，非十六进制字符串。 */
    uint64_t input_budget;    /* 文件字节总额；不含模型本身。 */
    uint64_t output_budget;   /* 未签 APK 字节总额。 */
    const gg_apk_callbacks_v1 *callbacks;
} gg_apk_request_v1;

typedef struct gg_apk_result_v1 {
    /* 调用前设置版本和可写大小；其余字段由库初始化。 */
    uint32_t abi_version;
    uint32_t struct_size;
    gg_apk_status status;
    gg_apk_stage stage;
    uint64_t bytes_written; /* 写回调确认接受的字节数。 */
    uint64_t files_written; /* 仅 GG_APK_OK 时有效。 */
    uint8_t output_sha256[32]; /* 仅 GG_APK_OK 时有效。 */
    uint32_t output_may_exist; /* 调过写回调即为 1，失败时调用方须清理本次槽。 */
    uint32_t reserved;         /* 库写零。 */
} gg_apk_result_v1;

/*
 * 同步调用；请求和回调在返回前保持有效，宿主不得并发修改模型输入或 ABI 结构。
 * 结构大小至少为 v1 的完整前缀，
 * 较大的结构只访问 v1 前缀。无效结果头不会被写入；所有 C++ 异常不得外泄。
 * 模型解析后、每个文件校验前后、每个 ZIP 条目前后及有界回调处检查取消。
 * 单文件摘要或当前条目写出不在内部强制打断；两者均受 256 MiB 总预算约束。
 */
gg_apk_status gg_android_player_private_assemble_v1(const gg_apk_request_v1 *request,
                                                     gg_apk_result_v1 *result);

#ifdef __cplusplus
}
#endif
#endif
