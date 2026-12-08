// test: sprite animation dev envelope validation, real load/run path and CLI receipt.
#include "engine/catalog.hpp"
#include "engine/animation.hpp"
#include "tools/sprite-anim-dev/dev.hpp"
#include "sprite_world_fixture.hpp"

#include <array>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <map>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

using namespace gg;
using namespace gg::runtime;
using namespace gg::sprite_anim_dev;
using sprite_world_test::Fixture;
using sprite_world_test::id;

namespace {
constexpr auto animated_profile = "gg-native-sprite-anim-dev-1";
constexpr const char* black = "#000000ff";
constexpr const char* half_red = "#800200ff";
constexpr const char* red = "#ff0300ff";

void ck(bool ok, const std::string& reason) {
    if (!ok) throw std::runtime_error(reason);
}

std::string write_file(const std::string& path, const std::string& content) {
    std::ofstream file(path, std::ios::binary);
    ck(static_cast<bool>(file), "open " + path);
    file << content;
    return path;
}

Fixture animated_fixture() {
    // 基础包必须和动画开发档声明同一 profile、profile hash 与能力集合。
    Fixture fixture{animated_profile};
    fixture.profile_hash = contracts::sprite_anim_profile_hash();
    fixture.manifest["runtimeProfileId"] = animated_profile;
    fixture.manifest["runtimeProfileHash"] = fixture.profile_hash;
    fixture.manifest["requiredCapabilities"] = Json::array({"graph1.base.v1", "render.webgl1.quad80.v1"});
    return fixture;
}

std::string write_base_bundle(const Fixture& fixture, const std::string& base_dir) {
    const auto manifest_raw = fixture.manifest.dump();
    std::filesystem::create_directories(base_dir + "/blocks");
    write_file(base_dir + "/manifest.json", manifest_raw);
    for (const auto& [key, bytes] : fixture.blocks) {
        ck(key.starts_with("sha256:"), "fixture block key is a sha256 URI");
        write_file(base_dir + "/blocks/" + key.substr(7), bytes);
    }
    return manifest_raw;
}

Json scalar_track(const char* field, Json keys) {
    return {{"fieldId", field}, {"targetEntityId", id(4)}, {"targetComponentId", nullptr},
        {"valueType", "f64"}, {"keys", std::move(keys)}};
}

Json tint_track(Json keys) {
    return {{"fieldId", "sprite.tint"}, {"targetEntityId", id(4)}, {"targetComponentId", id(5)},
        {"valueType", "rgba"}, {"keys", std::move(keys)}};
}

Json linear_key(std::uint64_t tick, double value) {
    return {{"tick", tick}, {"easing", "linear"}, {"value", value}};
}

Json rgba_key(std::uint64_t tick, const char* value) {
    return {{"tick", tick}, {"easing", "linear"}, {"value", value}};
}

Json plan_with(Json tracks, std::uint64_t duration_ticks, bool loop) {
    return {{"format", "gg-sprite-animation-plan/1"},
        {"trackRegistryHash", contracts::animation_track_registry_hash()},
        {"sourceKind", "dev_fixture"},
        {"players", Json::array({{{"componentId", id(40)}, {"ownerEntityId", id(4)},
            {"clipId", id(41)}, {"clipVersionId", id(42)},
            {"clipSourceHash", hash("sprite-animation-fixture-clip")},
            {"durationTicks", duration_ticks}, {"loop", loop}, {"tracks", std::move(tracks)}}})}};
}

Json envelope_for(const std::string& base_manifest_hash, const Json& plan,
                  const char* profile = animated_profile,
                  const std::string& profile_hash = contracts::sprite_anim_profile_hash()) {
    return {{"format", "gg-native-sprite-anim-artifact/1"}, {"profileId", profile},
        {"profileHash", profile_hash}, {"baseManifestHash", base_manifest_hash},
        {"animationPlanHash", hash(plan.dump())},
        {"capabilities", Json::array({"animation.sprite.tracks.v1"})}, {"animationPlan", plan}};
}

LoadedBundle load_fixture(const Fixture& fixture, const std::string& base_dir) {
    LoadedBundle loaded;
    const auto error = load_base_bundle(base_dir, animated_profile, fixture.profile_hash, loaded);
    ck(error.code.empty(), "load_base_bundle: " + error.code + " " + error.path);
    return loaded;
}

ServiceError run_record(const LoadedBundle& loaded, const Json& plan, std::uint64_t steps, Json& evidence) {
    // run_and_record 的契约是返回 ServiceError；底层实现抛错时保留原始错误码用于缺陷报告。
    try {
        return run_and_record(loaded.bundle, loaded.ir_blocks, animated_profile,
                              contracts::sprite_anim_profile_hash(), plan, steps, evidence);
    } catch (const Error& error) {
        throw std::runtime_error("run_and_record threw " + error.code);
    }
}
void check_positive(const Json& evidence) {
    ck(text(evidence.at("format")) == "gg-sprite-anim-dev-evidence/1", "evidence format");
    ck(evidence.at("stepsRequested").get<std::uint64_t>() == 5, "steps requested");
    ck(evidence.at("stepsRecorded").get<std::uint64_t>() == 5, "steps recorded");

    static constexpr std::array<double, 5> expected_x{0.0, 2.0, 4.0, 6.0, 8.0};
    static constexpr std::array<std::array<std::uint8_t, 4>, 5> expected_quad{{
        std::array<std::uint8_t, 4>{0, 0, 0, 255},
        std::array<std::uint8_t, 4>{128, 2, 0, 255},
        std::array<std::uint8_t, 4>{255, 3, 0, 255},
        std::array<std::uint8_t, 4>{255, 3, 0, 255},
        std::array<std::uint8_t, 4>{255, 3, 0, 255},
    }};
    static constexpr std::array<const char*, 5> expected_player_tint{black, half_red, red, red, red};

    const auto& ticks = evidence.at("ticks");
    ck(ticks.size() == 5, "five completed ticks");
    for (std::size_t index = 0; index < ticks.size(); ++index) {
        const auto& tick = ticks.at(index);
        ck(tick.at("completed") == true, "tick completed");
        ck(tick.at("step").get<std::uint64_t>() == index + 1, "tick step number");
        ck(tick.contains("tick"), "engine tick evidence");

        const auto& players = tick.at("players");
        ck(players.size() == 1, "one animation player per tick");
        const auto& player = players.at(0);
        ck(text(player.at("componentId")) == id(40), "player component identity");
        ck(text(player.at("entityId")) == id(4), "player entity identity");
        const auto& transform = player.at("transform");
        ck(transform.at("x").get<double>() == expected_x[index], "animated x");
        ck(transform.at("y").get<double>() == 0.0, "unanimated y");
        ck(transform.at("rotationRadians").get<double>() == 0.0, "unanimated rotation");
        ck(transform.at("scaleX").get<double>() == 1.0, "unanimated x scale");
        ck(transform.at("scaleY").get<double>() == 1.0, "unanimated y scale");
        ck(text(player.at("tint")) == expected_player_tint[index], "player tint");

        const auto& quads = tick.at("quads");
        const Json* sprite_quad = nullptr;
        for (const auto& quad : quads)
            if (text(quad.at("entityId")) == id(4) && text(quad.at("componentId")) == id(5))
                sprite_quad = &quad;
        ck(sprite_quad != nullptr, "sprite quad exists");
        std::array<std::uint8_t, 4> actual_quad{};
        for (std::size_t channel = 0; channel < 4; ++channel)
            actual_quad[channel] = sprite_quad->at("tintAt72").at(channel).get<std::uint8_t>();
        ck(actual_quad == expected_quad[index], "quad80 tint bytes at offset 72");
    }

    const auto& tick_state = ticks.at(4).at("animationState").at(0);
    ck(tick_state.at("finished") == true, "non-loop finishes at the last key");
    ck(tick_state.at("clipTick").get<std::uint64_t>() == 4, "clip tick reaches duration");
    const auto& final_state = evidence.at("animationState").at(0);
    ck(final_state.at("finished") == true && final_state.at("clipTick").get<std::uint64_t>() == 4,
       "final animation state agrees with the last tick");
}

void expect_run_error(const LoadedBundle& loaded, const Json& plan, const char* expected_code) {
    Json evidence;
    const auto error = run_record(loaded, plan, 1, evidence);
    ck(error.code == expected_code,
       "expected " + std::string(expected_code) + ", observed " + error.code);
}

struct CliResult {
    int exit_code = -1;
    std::string output;
};

CliResult run_cli(const std::filesystem::path& executable, const std::filesystem::path& envelope,
                  const std::filesystem::path& base_dir, const std::filesystem::path& out_dir) {
    const auto command = executable.string() + " " + envelope.string() + " " +
                         base_dir.string() + " " + out_dir.string() + " --steps 3";
    FILE* pipe = _popen(command.c_str(), "r");
    ck(pipe != nullptr, "start " + command);
    std::string output;
    std::array<char, 4096> buffer{};
    while (const auto count = std::fread(buffer.data(), 1, buffer.size(), pipe))
        output.append(buffer.data(), count);
    const int exit_code = _pclose(pipe);
    return {exit_code, std::move(output)};
}

void check_cli(const std::filesystem::path& root, const std::string& base_manifest_raw,
               const Json& plan, const std::filesystem::path& executable) {
    const auto base_hash = hash(base_manifest_raw);
    const auto good_env = write_file((root / "cli-env.json").string(),
                                     envelope_for(base_hash, plan).dump());
    auto bad_env_json = envelope_for(base_hash, plan);
    bad_env_json["baseManifestHash"] = "sha256:" + std::string(64, '0');
    const auto bad_env = write_file((root / "cli-env-bad.json").string(), bad_env_json.dump());
    const auto base_dir = (root / "cli-base").string();
    write_base_bundle(animated_fixture(), base_dir);
    const auto out_dir = root / "cli-out";
    std::filesystem::create_directories(out_dir);

    const auto good = run_cli(executable, good_env, base_dir, out_dir);
    ck(good.exit_code == 0, "CLI success exit 0, observed " + std::to_string(good.exit_code) +
       "; output=" + good.output);
    Json evidence;
    try { evidence = parse(read_envelope_file((out_dir / "receipt.json").string()), 1048576); }
    catch (const Error& error) { throw std::runtime_error("parse CLI receipt: " + error.code); }
    ck(text(evidence.at("format")) == "gg-sprite-anim-dev-evidence/1", "CLI receipt format");
    ck(evidence.at("stepsRequested").get<std::uint64_t>() == 3, "CLI requested steps");
    ck(evidence.at("stepsRecorded").get<std::uint64_t>() == 3, "CLI recorded steps");

    const auto bad = run_cli(executable, bad_env, base_dir, root / "cli-out-bad");
    ck(bad.exit_code == 2, "CLI hash mismatch exit 2, observed " + std::to_string(bad.exit_code));
    ck(bad.output.find("ANIMATION_BASE_HASH_MISMATCH") != std::string::npos,
       "CLI hash mismatch error code; output=" + bad.output);
}
} // namespace

int main() {
    try {
        const auto root = std::filesystem::absolute("sprite-anim-dev-e2e-test");
        std::filesystem::remove_all(root);
        std::filesystem::create_directories(root);
        const auto base_dir = (root / "base").string();
        const auto fixture = animated_fixture();
        const auto base_manifest_raw = write_base_bundle(fixture, base_dir);
        const auto base_hash = hash(base_manifest_raw);

        // 正常链：封套校验 → 实际 BundleLoader 装载 → run_and_record 逐步产出证据。
        const auto positive_plan = plan_with(Json::array({
            scalar_track("local.x", Json::array({linear_key(0, 0.0), linear_key(4, 8.0)})),
            tint_track(Json::array({rgba_key(0, black), rgba_key(2, red)})),
        }), 4, false);
        const auto envelope = envelope_for(base_hash, positive_plan);
        Json validated_plan;
        auto error = validate_envelope(envelope.dump(), base_manifest_raw, validated_plan);
        ck(error.code.empty(), "valid envelope: " + error.code + " " + error.path);
        const auto loaded = load_fixture(fixture, base_dir);
        Json evidence;
        error = run_record(loaded, validated_plan, 5, evidence);
        ck(error.code.empty(), "run_and_record: " + error.code + " " + error.path);
        check_positive(evidence);

        // 循环：5 次固定步后播放头为 0、1、2、0、1。
        const auto loop_plan = plan_with(Json::array({
            scalar_track("local.x", Json::array({linear_key(0, 0.0), linear_key(2, 20.0)}))
        }), 2, true);
        error = run_record(loaded, loop_plan, 5, evidence);
        ck(error.code.empty(), "loop run: " + error.code + " " + error.path);
        const auto& loop_ticks = evidence.at("ticks");
        ck(loop_ticks.size() == 5, "loop recorded five ticks");
        static constexpr std::array<std::uint64_t, 5> expected_loop_ticks{0, 1, 2, 0, 1};
        for (std::size_t index = 0; index < loop_ticks.size(); ++index) {
            ck(loop_ticks.at(index).at("completed") == true, "loop tick completed");
            ck(loop_ticks.at(index).at("animationState").at(0).at("clipTick").get<std::uint64_t>() ==
               expected_loop_ticks[index], "loop period");
        }
        ck(evidence.at("animationState").at(0).at("finished") == false, "loop does not finish");

        // 负例：先由封套哈希/profile 拒绝，再由计划解析和目标绑定拒绝。
        Json bad_base = envelope;
        bad_base["baseManifestHash"] = "sha256:" + std::string(64, '0');
        Json ignored;
        error = validate_envelope(bad_base.dump(), base_manifest_raw, ignored);
        ck(error.code == "ANIMATION_BASE_HASH_MISMATCH", "base hash rejection: " + error.code);

        Json bad_plan_hash = envelope;
        bad_plan_hash["animationPlanHash"] = "sha256:" + std::string(64, 'f');
        error = validate_envelope(bad_plan_hash.dump(), base_manifest_raw, ignored);
        ck(error.code == "ANIMATION_PLAN_HASH_MISMATCH", "plan hash rejection: " + error.code);

        Json old_profile = envelope;
        old_profile["profileId"] = "gg-wasm32-graph1-sprite-png-dev-1";
        error = validate_envelope(old_profile.dump(), base_manifest_raw, ignored);
        ck(error.code == "ANIMATION_PROFILE_MISMATCH", "profile rejection: " + error.code);

        expect_run_error(loaded, plan_with(Json::array({
            scalar_track("invalid.local.x", Json::array({linear_key(0, 0.0), linear_key(4, 8.0)}))
        }), 4, false), "ANIMATION_TRACK_UNREGISTERED");

        expect_run_error(loaded, plan_with(Json::array({
            scalar_track("local.x", Json::array({linear_key(0, 0.0), linear_key(4, 8.0)})),
            {{"fieldId", "sprite.tint"}, {"targetEntityId", id(4)}, {"targetComponentId", nullptr},
             {"valueType", "rgba"}, {"keys", Json::array({rgba_key(0, black)})}}
        }), 4, false), "ANIMATION_TRACK_TARGET");

        // CLI 使用真实进程路径，并读取磁盘上的封套、基础包与回执。
        check_cli(root, base_manifest_raw, positive_plan, std::filesystem::current_path() / "gg-sprite-anim-dev.exe");
        std::filesystem::remove_all(root);
        std::cout << "sprite anim dev tests passed\n";
        return 0;
    } catch (const std::exception& e) {
        std::cerr << e.what() << "\n";
        return 1;
    }
}








