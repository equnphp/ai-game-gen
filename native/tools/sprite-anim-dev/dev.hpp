// 精灵动画私有开发档：装载、校验与证据。协议 sprite-animation-tracks-dev.1。
// base-dir 放 manifest.json 与 blocks/<sha256>.bin；封套 JSON 经 schema_check 后按哈希链装载。
#pragma once
#include "engine/animation.hpp"
#include "engine/runner.hpp"
#include <map>
#include <string>
#include <vector>
namespace gg::sprite_anim_dev {
std::string read_envelope_file(const std::string& path);

struct ServiceError {
    std::string code, message_key, path;
    bool retryable = false;
};

// 校验封套（schema_check + 哈希链 + profile 匹配）。
ServiceError validate_envelope(const std::string& envelope_json,
                               const std::string& base_manifest_raw,
                               Json& out_plan);

// 从 base-dir 经 BundleLoader 装载基础包。
struct LoadedBundle {
    Json bundle;
    std::map<std::string, std::string> ir_blocks;
    std::string manifest_raw;
};
ServiceError load_base_bundle(const std::string& base_dir,
                              const std::string& profile,
                              const std::string& profile_hash,
                              LoadedBundle& out);

// 装载动画并运行 N 步，写 evidence JSON 到 out_evidence。
ServiceError run_and_record(const Json& bundle,
                            const std::map<std::string, std::string>& ir_blocks,
                            const std::string& profile,
                            const std::string& profile_hash,
                            const Json& plan_json,
                            std::uint64_t steps,
                            Json& out_evidence);
}


