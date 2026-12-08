// 精灵动画私有开发档 CLI：校验封套→装载→运行动画→写证据。
// 用法：gg-sprite-anim-dev <envelope.json> <base-dir> <out-dir> [--steps N]
// 退出码：0 成功并写出 out-dir/receipt.json；2 校验或运行失败（stdout 输出 {"code":...}）；3 参数错误。
#include "tools/sprite-anim-dev/dev.hpp"
#include <filesystem>
#include <fstream>
#include <iostream>
using namespace gg;
using namespace gg::sprite_anim_dev;

int main(int argc, char** argv) {
    if (argc < 4) {
        std::cerr << "Usage: gg-sprite-anim-dev <envelope.json> <base-dir> <out-dir> [--steps N]\n";
        return 3;
    }
    std::uint64_t steps = 60;
    for (int i = 4; i < argc; ++i)
        if (std::string(argv[i]) == "--steps" && i + 1 < argc) steps = std::strtoull(argv[i + 1], nullptr, 10);
    const std::string envelope_path = argv[1], base_dir = argv[2], out_dir = argv[3];
    const auto fail = [](const ServiceError& error) {
        std::cout << Json{{"code", error.code}}.dump() << '\n';
        return 2;
    };
    try {
        const auto envelope_raw = read_envelope_file(envelope_path);
        Json envelope;
        try { envelope = parse(envelope_raw, 1048576); }
        catch (const Error&) { return fail(ServiceError{"INVALID_MESSAGE", "sprite_anim_dev.INVALID_MESSAGE", envelope_path, false}); }
        // 封套档位先核：装载前就拒绝旧档，避免用错误 profile 去读基础包。
        if (!envelope.contains("profileId") || text(envelope.at("profileId")) != "gg-native-sprite-anim-dev-1")
            return fail(ServiceError{"ANIMATION_PROFILE_MISMATCH", "sprite_anim_dev.ANIMATION_PROFILE_MISMATCH", envelope_path, false});
        // base-dir 内 manifest.json 与 blocks/ 由 load_base_bundle 读取。
        LoadedBundle loaded;
        if (auto error = load_base_bundle(base_dir, text(envelope.at("profileId")), text(envelope.at("profileHash")), loaded); !error.code.empty()) return fail(error);
        // 用真实 manifest 核封套哈希链与计划。
        Json plan;
        if (auto error = validate_envelope(envelope_raw, loaded.manifest_raw, plan); !error.code.empty()) return fail(error);
        Json evidence;
        if (auto error = run_and_record(loaded.bundle, loaded.ir_blocks, text(envelope.at("profileId")), text(envelope.at("profileHash")), plan, steps, evidence); !error.code.empty()) return fail(error);
        // 写 receipt.json（确定性内容，不含时间戳）。
        std::filesystem::create_directories(out_dir);
        std::ofstream out(out_dir + "/receipt.json", std::ios::binary);
        out << evidence.dump();
        return out ? 0 : 2;
    } catch (const Error& error) {
        return fail(ServiceError{error.code, "sprite_anim_dev." + error.code, envelope_path, false});
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 2;
    }
}
