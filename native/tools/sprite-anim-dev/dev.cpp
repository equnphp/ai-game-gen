#include "tools/sprite-anim-dev/dev.hpp"
#include "contracts.hpp"
#include "engine/catalog.hpp"
#include "engine/resource.hpp"
#include <fstream>
#include <algorithm>
#include <set>
namespace gg::sprite_anim_dev {
using gg::Json;
using gg::Error;
using gg::runtime::WorldRunner;
using gg::runtime::BundleLoader;
using gg::runtime::RunState;
namespace {
std::string read_file(const std::string& path) {
    std::ifstream in(path, std::ios::binary);
    return std::string(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
}
ServiceError ok() { return {}; }
ServiceError make_err(const std::string& code, const std::string& path = {}) {
    return ServiceError{code, "sprite_anim_dev." + code, path, false};
}
// 开发驱动专用的 UUIDv4：00000000-0000-4000-8000-<12 位十六进制序号>。
std::string dev_uuid(unsigned serial) {
    char out[37];
    std::snprintf(out, sizeof out, "00000000-0000-4000-8000-%012x", serial);
    return out;
}

std::string base64_encode(const std::string& bytes) {
    constexpr std::string_view alphabet =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string result;
    for (std::size_t i = 0; i < bytes.size(); i += 3) {
        const auto a = static_cast<unsigned char>(bytes[i]);
        const auto b = i + 1 < bytes.size() ? static_cast<unsigned char>(bytes[i + 1]) : 0;
        const auto c = i + 2 < bytes.size() ? static_cast<unsigned char>(bytes[i + 2]) : 0;
        result += alphabet[a >> 2];
        result += alphabet[((a & 3) << 4) | (b >> 4)];
        result += i + 1 < bytes.size() ? alphabet[((b & 15) << 2) | (c >> 6)] : '=';
        result += i + 2 < bytes.size() ? alphabet[c & 63] : '=';
    }
    return result;
}
// 驱动 BundleLoader 的资源请求循环：pending 是构造 reader 时传入的请求收集队列（同一份向量），
// 每轮 pump 后按请求回 manifest 或块字节；缺块、回复不被接受或超过轮数都算装载失败。
bool pump_loader(BundleLoader& reader, std::vector<Json>& pending, const std::string& manifest_key,
                 const std::string& manifest_raw, const std::map<std::string, std::string>& blocks) {
    for (unsigned pass = 0; pass < 12 && !reader.ready(); ++pass) {
        reader.pump();
        auto requests = std::exchange(pending, {});
        for (const auto& request : requests) {
            const auto& params = request.at("params");
            const auto key = text(params.at("hash"));
            const auto block = blocks.find(key);
            if (key != manifest_key && block == blocks.end()) return false;
            const auto& bytes = key == manifest_key ? manifest_raw : block->second;
            const Json reply = {{"protocolVersion", "1.0"}, {"epoch", request.at("epoch")},
                {"runtimeId", request.at("runtimeId")}, {"requestId", request.at("requestId")},
                {"ok", true},
                {"data", {{"offset", "0"}, {"eof", true},
                    {"decodedBytes", bytes.size()}, {"base64", base64_encode(bytes)}}}};
            if (!reader.accepts(reply)) return false;
            reader.complete(reply);
        }
    }
    return reader.ready();
}
} // anon

std::string read_envelope_file(const std::string& path) {
    std::ifstream in(path, std::ios::binary);
    return std::string(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
}

ServiceError validate_envelope(const std::string& envelope_json,
                               const std::string& base_manifest_raw, Json& out_plan) {
    Json envelope;
    try { envelope = parse(envelope_json, 1048576); }
    catch (const Error&) { return make_err("INVALID_MESSAGE"); }
    // 先做显式身份核对，给出准确错误码；结构问题最后再按冻结 Schema 校验。
    // 任一必需字段缺失或类型不对都属于 INVALID_MESSAGE。
    try {
        if (text(envelope.at("profileId")) != "gg-native-sprite-anim-dev-1")
            return make_err("ANIMATION_PROFILE_MISMATCH");
        if (text(envelope.at("baseManifestHash")) != hash(base_manifest_raw))
            return make_err("ANIMATION_BASE_HASH_MISMATCH");
        const auto& plan = envelope.at("animationPlan");
        if (hash(plan.dump()) != text(envelope.at("animationPlanHash")))
            return make_err("ANIMATION_PLAN_HASH_MISMATCH");
        if (text(plan.at("trackRegistryHash")) != contracts::animation_track_registry_hash())
            return make_err("ANIMATION_TRACK_REGISTRY_MISMATCH");
        schema_check(envelope, parse(animation_plan_json, 1048576));
        out_plan = plan;
        return ok();
    } catch (const Error& e) { return make_err(e.code == "TYPE_MISMATCH" ? "INVALID_MESSAGE" : e.code); }
}

ServiceError load_base_bundle(const std::string& base_dir,
                              const std::string& profile,
                              const std::string& profile_hash, LoadedBundle& out) {
    const auto manifest_raw = read_file(base_dir + "/manifest.json");
    const auto manifest_key = hash(manifest_raw);
    std::map<std::string, std::string> blocks;
    for (std::filesystem::directory_iterator it(base_dir + "/blocks"), end; it != end; ++it) {
        const auto stem = it->path().stem().string();
        if (stem.size() != 64) continue;
        bool hex_ok = true;
        for (char c : stem)
            if (!std::isxdigit(static_cast<unsigned char>(c))) { hex_ok = false; break; }
        if (!hex_ok) continue;
        blocks.emplace("sha256:" + stem, read_file(it->path().string()));
    }
    std::size_t total = manifest_raw.size();
    for (const auto& [key, bytes] : blocks) total += bytes.size();
    const auto artifact = Json{{"artifactId", dev_uuid(0x100)}, {"kind", "runtime_bundle"},
        {"manifestHash", manifest_key}, {"contentHash", manifest_key},
        {"bytes", std::to_string(total)}};
    // 装载身份必须是 UUID：开发驱动用固定的开发命名空间，请求号递增。
    unsigned serial = 0x200;
    std::vector<Json> pending;
    BundleLoader reader(artifact, dev_uuid(0x101), dev_uuid(0x102), profile, profile_hash,
        [&] { return dev_uuid(serial++); },
        [&](const Json& request) { pending.push_back(request); });
    if (!pump_loader(reader, pending, manifest_key, manifest_raw, blocks) || reader.failed()) return make_err("BUNDLE_LOAD_FAILED");
    out.bundle = reader.bundle();
    out.ir_blocks = reader.ir_blocks();
    out.manifest_raw = manifest_raw;
    return ok();
}

ServiceError run_and_record(const Json& bundle,
                            const std::map<std::string, std::string>& ir_blocks,
                            const std::string& profile,
                            const std::string& profile_hash, const Json& plan_json,
                            std::uint64_t steps, Json& out_evidence) {
    runtime::AnimationPlan plan;
    const auto issues = runtime::parse_animation_plan(plan_json, plan);
    if (!issues.empty()) return make_err(issues.front().code, issues.front().path);
    const auto validate_issues = runtime::validate_animation_plan(plan);
    if (!validate_issues.empty()) return make_err(validate_issues.front().code, validate_issues.front().path);
    // 记录每个 player 所属实体，证据按 player.componentId 排序。
    std::vector<std::pair<std::string, std::string>> owners;
    for (const auto& player : plan.players) owners.emplace_back(player.component_id, player.owner_entity);
    // SceneWorld 要求世界 id 是 UUID；开发驱动用固定的开发世界标识。
    runtime::WorldRunner runner(dev_uuid(0xa1), bundle, ir_blocks, profile, profile_hash);
    try {
        runner.attach_animation(std::move(plan));
        runner.start();
    } catch (const Error& error) { return make_err(error.code); }
    Json ticks = Json::array();
    for (std::uint64_t step = 1; step <= steps && runner.state() == runtime::RunState::running; ++step) {
        runtime::TickReceipt receipt;
        try { receipt = runner.fixed_step(); }
        catch (const Error& error) { return make_err(error.code); }
        if (!receipt.completed) {
            // 候选失败：保留上一帧的证据并记录错误码，不写半帧。
            Json codes = Json::array();
            for (const auto& item : receipt.diagnostics) codes.push_back(item.at("code"));
            ticks.push_back({{"step", step}, {"completed", false}, {"diagnostics", codes}});
            break;
        }
        const auto& scene = runner.published_scene();
        Json players = Json::array();
        for (const auto& [component, owner] : owners) {
            const auto& entity = scene.entity(owner);
            const auto& transform = entity.transform;
            std::string tint = "null";
            // 旧 fixture 的回执仍记录其实体级覆盖值。
            const auto fixture_tint = entity.sprite_tints.find("");
            if (fixture_tint != entity.sprite_tints.end()) {
                static constexpr const char* hex = "0123456789abcdef";
                tint = "#";
                for (const auto channel : fixture_tint->second) { tint += hex[channel >> 4]; tint += hex[channel & 15]; }
            }
            players.push_back({{"componentId", component}, {"entityId", owner},
                {"transform", {{"x", transform.position.x}, {"y", transform.position.y},
                    {"rotationRadians", transform.rotation_radians},
                    {"scaleX", transform.scale.x}, {"scaleY", transform.scale.y}}},
                {"tint", tint}});
        }
        // quad80：与最终 quad 同序，偏移 72 起的四个字节是该 quad 实际输出的 tint。
        runtime::SpriteFrame frame;
        try { frame = runner.sprite_frame(1, step, 1); }
        catch (const Error& error) { return make_err(error.code); }
        Json quads = Json::array();
        const auto& geometry = frame.payload.at("geometry");
        const auto bytes = runtime::decode_base64(text(geometry.at("base64")), geometry.at("decodedBytes").get<std::size_t>());
        for (std::size_t at = 0; at + 80 <= bytes.size(); at += 80) {
            Json tint = Json::array();
            for (std::size_t channel = 0; channel < 4; ++channel)
                tint.push_back(static_cast<std::uint8_t>(bytes[at + 72 + channel]));
            const auto source = at / 80 < frame.sources.size() ? frame.sources[at / 80] : std::pair<std::string, std::string>{};
            quads.push_back({{"entityId", source.first}, {"componentId", source.second}, {"tintAt72", tint}});
        }
        ticks.push_back({{"step", step}, {"completed", true},
            {"tick", frame.payload.at("tick")}, {"players", players}, {"quads", quads},
            {"animationState", runner.animation_state()}});
    }
    out_evidence = {{"format", "gg-sprite-anim-dev-evidence/1"}, {"stepsRequested", steps},
        {"stepsRecorded", ticks.size()}, {"finalState", runner.state() == runtime::RunState::running ? "running" :
            runner.state() == runtime::RunState::failed ? "failed" : "stopped"},
        {"animationState", runner.animation_state()}, {"ticks", ticks}};
    return ok();
}
} // namespace gg::sprite_anim_dev
