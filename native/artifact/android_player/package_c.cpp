#include "package_c.h"
#include "package.hpp"

#ifdef GG_ASSEMBLER_EMBED_BUILD_ID
#include "apk-assembler-build-id.hpp"
// 保留在模块原字节供离线扫描，不新增 ABI 或身份查询符号。
static const volatile char gg_assembler_build_id[] = GG_APK_ASSEMBLER_BUILD_ID;
#endif

#ifndef MBEDTLS_CONFIG_FILE
#define MBEDTLS_CONFIG_FILE "gg_mbedtls_config.h"
#endif
#include <mbedtls/sha256.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <cstring>
#include <exception>
#include <limits>
#include <new>
#include <ostream>
#include <set>
#include <span>
#include <streambuf>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace gg::android_player::detail {
AssemblyReceipt assemble_cancellable(const Package&, std::ostream&, bool (*)(void*) noexcept, void*);
}

namespace {
using namespace gg::android_player;
using Json = nlohmann::json;

struct Failure { gg_apk_status code; };

void need(bool condition, gg_apk_status code) {
    if (!condition) throw Failure{code};
}

void keys(const Json& object, std::initializer_list<std::string_view> names) {
    need(object.is_object() && object.size() == names.size(), GG_APK_MODEL_INVALID);
    for (auto name : names) need(object.contains(name), GG_APK_MODEL_INVALID);
}

bool relative_name(std::string_view name) {
    if (name.empty() || name.size() > 512 || name.front() == '/') return false;
    for (std::size_t start = 0;;) {
        auto end = name.find('/', start);
        const bool final = end == std::string_view::npos;
        if (final) end = name.size();
        const auto segment = name.substr(start, end - start);
        if (segment.empty() || segment.size() > 255 || segment.front() == '.' || segment.back() == '.') return false;
        for (const char c : segment) {
            if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                  (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.')) return false;
        }
        const auto dot = segment.find('.');
        std::string stem(segment.substr(0, dot));
        std::transform(stem.begin(), stem.end(), stem.begin(), [](char c) {
            return c >= 'A' && c <= 'Z' ? static_cast<char>(c - 'A' + 'a') : c;
        });
        if (stem == "con" || stem == "prn" || stem == "aux" || stem == "nul" ||
            (stem.size() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) &&
             stem.back() >= '0' && stem.back() <= '9')) return false;
        if (final) return true;
        start = end + 1;
    }
}

std::string digest_text(const std::uint8_t (&bytes)[32]) {
    constexpr std::string_view hex = "0123456789abcdef";
    std::string output = "sha256:";
    for (const auto byte : bytes) {
        output.push_back(hex[byte >> 4]);
        output.push_back(hex[byte & 15]);
    }
    return output;
}

bool digest_valid(std::string_view value) {
    return value.size() == 71 && value.starts_with("sha256:") &&
        std::all_of(value.begin() + 7, value.end(), [](char c) {
            return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
        });
}

struct Context {
    const gg_apk_callbacks_v1& callbacks;
    gg_apk_result_v1& result;
    gg_apk_status failure = GG_APK_OK;
    bool stopped = false;

    void stop(gg_apk_status code) noexcept {
        if (!stopped) failure = code;
        stopped = true;
    }

    bool cancelled() noexcept {
        if (stopped) return true;
        if (callbacks.cancelled(callbacks.context) != 0) {
            stop(GG_APK_CANCELLED);
            return true;
        }
        return false;
    }
};

bool cancellation(void* opaque) noexcept {
    return static_cast<Context*>(opaque)->cancelled();
}

struct Descriptor {
    std::string path;
    std::string hash;
    std::uint64_t size;
};

Descriptor descriptor(const Json& row, std::uint64_t& remaining) {
    keys(row, {"path", "bytes", "sha256"});
    need(row["path"].is_string() && row["sha256"].is_string() && row["bytes"].is_number_unsigned(),
         GG_APK_MODEL_INVALID);
    Descriptor value{row["path"].get<std::string>(), row["sha256"].get<std::string>(),
                     row["bytes"].get<std::uint64_t>()};
    need(relative_name(value.path) && digest_valid(value.hash), GG_APK_MODEL_INVALID);
    need(value.size <= remaining, GG_APK_INPUT_BUDGET_EXCEEDED);
    remaining -= value.size;
    return value;
}

File read_file(Context& context, const Descriptor& descriptor) {
    context.result.stage = GG_APK_STAGE_READ;
    need(descriptor.size <= std::numeric_limits<std::size_t>::max(), GG_APK_INPUT_BUDGET_EXCEEDED);
    std::vector<std::uint8_t> bytes(static_cast<std::size_t>(descriptor.size));
    std::size_t offset = 0;
    do {
        if (context.cancelled()) throw Failure{context.failure};
        const auto available = bytes.size() - offset;
        const auto capacity = std::min<std::size_t>(available, GG_ANDROID_PLAYER_CHUNK_BYTES);
        std::size_t received = 0;
        std::uint64_t actual_size = std::numeric_limits<std::uint64_t>::max();
        const auto code = context.callbacks.read(context.callbacks.context, descriptor.path.data(),
            descriptor.path.size(), offset, capacity ? bytes.data() + offset : nullptr,
            capacity, &received, &actual_size);
        if (code != GG_APK_READ_OK) {
            context.stop(code == GG_APK_READ_NOT_FOUND ? GG_APK_INPUT_MISSING : GG_APK_INPUT_READ_FAILED);
            throw Failure{context.failure};
        }
        if (actual_size != descriptor.size || received > capacity || (capacity && received == 0)) {
            context.stop(GG_APK_INPUT_READ_FAILED);
            throw Failure{context.failure};
        }
        offset += received;
    } while (offset < bytes.size());
    if (context.cancelled()) throw Failure{context.failure};
    need(sha256(bytes) == descriptor.hash, GG_APK_INPUT_HASH_MISMATCH);
    if (context.cancelled()) throw Failure{context.failure};
    return File{descriptor.path, descriptor.hash, std::move(bytes)};
}

class Output final : public std::streambuf {
public:
    Output(Context& context, std::uint64_t budget) : context_(context), budget_(budget) {
        mbedtls_sha256_init(&hash_);
        if (mbedtls_sha256_starts(&hash_, 0) != 0) throw Failure{GG_APK_INTERNAL_ERROR};
    }
    ~Output() override { mbedtls_sha256_free(&hash_); }

    bool finish(std::uint8_t (&digest)[32]) noexcept {
        return mbedtls_sha256_finish(&hash_, digest) == 0;
    }

private:
    std::streamsize xsputn(const char* data, std::streamsize requested) override {
        if (requested < 0 || context_.stopped) return 0;
        if (requested > 0) context_.result.stage = GG_APK_STAGE_WRITE;
        std::streamsize completed = 0;
        while (completed < requested) {
            if (context_.cancelled()) break;
            const auto chunk = std::min<std::uint64_t>(
                static_cast<std::uint64_t>(requested - completed), GG_ANDROID_PLAYER_CHUNK_BYTES);
            if (chunk > budget_ - context_.result.bytes_written) {
                context_.stop(GG_APK_OUTPUT_BUDGET_EXCEEDED);
                break;
            }
            context_.result.output_may_exist = 1;
            std::size_t accepted = 0;
            const auto code = context_.callbacks.write(context_.callbacks.context,
                reinterpret_cast<const std::uint8_t*>(data + completed), static_cast<std::size_t>(chunk), &accepted);
            if (accepted > chunk) {
                context_.stop(GG_APK_OUTPUT_WRITE_FAILED);
                break;
            }
            if (accepted != 0) {
                context_.result.bytes_written += accepted;
                completed += static_cast<std::streamsize>(accepted);
                if (mbedtls_sha256_update(&hash_, reinterpret_cast<const unsigned char*>(data + completed - accepted),
                                          accepted) != 0) {
                    context_.stop(GG_APK_INTERNAL_ERROR);
                    break;
                }
            }
            if (code != 0 || accepted == 0) {
                context_.stop(GG_APK_OUTPUT_WRITE_FAILED);
                break;
            }
        }
        return completed;
    }

    int_type overflow(int_type value) override {
        if (traits_type::eq_int_type(value, traits_type::eof())) return traits_type::not_eof(value);
        const char byte = traits_type::to_char_type(value);
        return xsputn(&byte, 1) == 1 ? value : traits_type::eof();
    }

    Context& context_;
    std::uint64_t budget_;
    mbedtls_sha256_context hash_{};
};

Package read_model(Context& context, const gg_apk_request_v1& request) {
    context.result.stage = GG_APK_STAGE_MODEL;
    if (context.cancelled()) throw Failure{context.failure};
    // 摘要与解析必须消费同一份库内副本，不能两次读取可变的宿主缓冲区。
    const std::vector<std::uint8_t> owned_model(request.model_bytes,
        request.model_bytes + static_cast<std::size_t>(request.model_length));
    const auto model = std::span<const std::uint8_t>(owned_model);
    if (context.cancelled()) throw Failure{context.failure};
    need(sha256(model) == digest_text(request.model_sha256), GG_APK_MODEL_HASH_MISMATCH);
    const auto body = Json::parse(model.begin(), model.end());
    const auto canonical = body.dump();
    need(canonical.size() == model.size() &&
         std::string_view(canonical) == std::string_view(reinterpret_cast<const char*>(model.data()), model.size()),
         GG_APK_MODEL_INVALID);
    keys(body, {"schema", "manifest", "dex", "resources", "assets"});
    need(body["schema"] == "gg-android-player-assembly-input/1", GG_APK_MODEL_INVALID);
    const auto& meta = body.at("manifest");
    keys(meta, {"applicationId", "versionCode", "versionName", "label", "orientation", "debuggable"});
    need(meta["versionCode"].is_number_unsigned() && meta["versionCode"].get<std::uint64_t>() <=
         std::numeric_limits<std::uint32_t>::max(), GG_APK_MODEL_INVALID);
    const auto orientation = meta.at("orientation").get<std::string>();
    need(orientation == "auto" || orientation == "portrait" || orientation == "landscape", GG_APK_MODEL_INVALID);
    Package package;
    package.manifest = Manifest{meta.at("applicationId").get<std::string>(), meta.at("versionName").get<std::string>(),
        meta.at("label").get<std::string>(), meta["versionCode"].get<std::uint32_t>(),
        orientation == "auto" ? Orientation::unspecified : orientation == "portrait" ? Orientation::portrait : Orientation::landscape,
        meta.at("debuggable").get<bool>()};
    const auto& resources = body.at("resources");
    const auto& assets = body.at("assets");
    need(resources.is_array() && resources.size() == 7 && assets.is_array() && assets.size() <= 65525,
         GG_APK_MODEL_INVALID);
    auto remaining = request.input_budget;
    const auto dex = descriptor(body.at("dex"), remaining);
    need(dex.path == "classes.dex", GG_APK_MODEL_INVALID);
    std::vector<Descriptor> resource_files;
    std::vector<Descriptor> asset_files;
    const std::set<std::string> allowed_resources = {
        "res/drawable/player_icon_mark.xml", "res/mipmap-anydpi-v26/player_icon.xml",
        "res/mipmap-mdpi-v4/player_icon.png", "res/mipmap-hdpi-v4/player_icon.png",
        "res/mipmap-xhdpi-v4/player_icon.png", "res/mipmap-xxhdpi-v4/player_icon.png",
        "res/mipmap-xxxhdpi-v4/player_icon.png"};
    std::set<std::string> seen_resources;
    for (const auto& row : resources) {
        auto file = descriptor(row, remaining);
        need(allowed_resources.contains(file.path) && seen_resources.insert(file.path).second, GG_APK_MODEL_INVALID);
        resource_files.push_back(std::move(file));
    }
    for (const auto& row : assets) {
        auto file = descriptor(row, remaining);
        need(file.path.starts_with("assets/game/") || file.path.starts_with("assets/licenses/"), GG_APK_MODEL_INVALID);
        asset_files.push_back(std::move(file));
    }
    // 模型解析后先检查取消，再启动任何读取回调。
    if (context.cancelled()) throw Failure{context.failure};
    package.dex = read_file(context, dex);
    for (const auto& value : resource_files) package.resources.push_back(read_file(context, value));
    for (const auto& value : asset_files) package.assets.push_back(read_file(context, value));
    return package;
}
} // namespace

extern "C" gg_apk_status gg_android_player_private_assemble_v1(const gg_apk_request_v1* request,
                                                               gg_apk_result_v1* result) {
#ifdef GG_ASSEMBLER_EMBED_BUILD_ID
    // 防止链接器在清理未使用节时移除身份字符串。
    (void)gg_assembler_build_id[0];
#endif
    if (!result || result->abi_version != GG_ANDROID_PLAYER_PRIVATE_ABI_V1 ||
        result->struct_size < sizeof(gg_apk_result_v1)) return GG_APK_ABI_INVALID;
    result->status = GG_APK_OK;
    result->stage = GG_APK_STAGE_INIT;
    result->bytes_written = 0;
    result->files_written = 0;
    std::memset(result->output_sha256, 0, sizeof(result->output_sha256));
    result->output_may_exist = 0;
    result->reserved = 0;
    if (!request || request->abi_version != GG_ANDROID_PLAYER_PRIVATE_ABI_V1 ||
        request->struct_size < sizeof(gg_apk_request_v1) || !request->callbacks ||
        request->callbacks->abi_version != GG_ANDROID_PLAYER_PRIVATE_ABI_V1 ||
        request->callbacks->struct_size < sizeof(gg_apk_callbacks_v1)) {
        result->status = GG_APK_ABI_INVALID;
        return result->status;
    }
    const auto& callbacks = *request->callbacks;
    if (!callbacks.read || !callbacks.write || !callbacks.cancelled || !request->model_bytes ||
        request->model_length == 0 || request->model_length > GG_ANDROID_PLAYER_MAX_BYTES ||
        request->model_length > std::numeric_limits<std::size_t>::max() ||
        request->input_budget > GG_ANDROID_PLAYER_MAX_BYTES || request->output_budget > GG_ANDROID_PLAYER_MAX_BYTES) {
        result->status = GG_APK_ARGUMENT_INVALID;
        return result->status;
    }
    Context context{callbacks, *result};
    try {
        auto package = read_model(context, *request);
        result->stage = GG_APK_STAGE_ASSEMBLE;
        if (context.cancelled()) throw Failure{context.failure};
        Output output(context, request->output_budget);
        std::ostream stream(&output);
        const auto receipt = gg::android_player::detail::assemble_cancellable(package, stream, cancellation, &context);
        // 最后一次写成功后也须复查取消，不能把已取消的作业报告成成功。
        if (context.cancelled()) throw Failure{context.failure};
        need(stream.good() && receipt.bytes == result->bytes_written && output.finish(result->output_sha256),
             GG_APK_INTERNAL_ERROR);
        result->files_written = receipt.files;
        result->stage = GG_APK_STAGE_DONE;
        result->status = GG_APK_OK;
    } catch (const Failure& failure) {
        result->status = failure.code;
    } catch (const std::bad_alloc&) {
        result->status = GG_APK_OUT_OF_MEMORY;
    } catch (const Json::exception&) {
        result->status = GG_APK_MODEL_INVALID;
    } catch (...) {
        result->status = context.stopped ? context.failure : GG_APK_ASSEMBLY_FAILED;
    }
    return result->status;
}
