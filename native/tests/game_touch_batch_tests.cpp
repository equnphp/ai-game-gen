// 失败路径通过真实 Game ABI 与固定步检查，错误报文不能留下部分输入。
#include "game_touch_fixture.hpp"
#include "game-build.hpp"
#include <limits>
#include <cstdlib>

namespace {
bool probe_reentry = false;
int32_t reentry_status = 0;

void passed(const char* label) { std::cout << "PASS " << label << std::endl; }

void run(const std::string& selected) {
    using namespace touch_test;
    // 本夹具必须使用 PNG 档身份，避免将 APK 档位能力误当作本回归覆盖。
    check(std::string(gg::game::profile_id) == "gg-wasm32-graph1-sprite-png-dev-1", "PNG fixture profile");
    sprite_world_test::Fixture fixture;
    fixture.manifest["inputMaps"][id(12)]["actions"][id(13)]["bindings"] = Json::array({
        {{"device", "touch"}, {"control", "primary/position/x"}, {"scale", 1}},
        {{"device", "touch"}, {"control", "primary/position/y"}, {"scale", 1}}});
    fixture.manifest["inputMaps"][id(12)]["actions"][id(13)]["family"] = "position";
    probe_reentry = true;
    const auto runtime = load_runtime(fixture);
    probe_reentry = false;
    check(reentry_status == -9, "D reentrant callback must return -9");
    passed("D-reentry");
    check(answer(host().requests.size() - 1, describe_data()) == 0, "describe");
    reply(); reply(); reply(false);
    const auto pending = text(host().requests.back().at("params").at("frameId"));
    check(touch(gg_game_touch_frame, frame_packet(runtime, pending)) == -5, "C first frame unpresented");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 1, 1, 1, 60, 70)})) == -2, "D not ready");
    check(touch(gg_game_touch_frame, frame_packet(id(7777), pending)) == -2, "D unknown runtime");
    passed("C-first-frame D-unavailable");
    reply(); reply();
    check(submit(request("runtime.start", {{"runtimeId", runtime}})).at("ok") == true, "start");
    check(touch(gg_game_touch_frame, frame_packet(runtime)) == 0, "present drawn frame");
    if (selected == "C-frames") {
    step(runtime); reply(); reply(); reply(false);
    const auto newest = host().drawn;
    const auto number = std::stoull(newest);
    check(number > 1, "C fixture must have two drawn frames");
    const auto before_frames = position(runtime);
    for (const auto& frame : {std::to_string(number - 1), std::to_string(number + 1), std::string("18446744073709551615")})
        check(touch(gg_game_touch_frame, frame_packet(runtime, frame)) == -5, "C non-latest frame rejected: " + frame);
    check(touch(gg_game_touch_frame, frame_packet(runtime, newest)) == 0, "C latest frame accepted after rejections");
    step(runtime); expect(runtime, before_frames, "C rejected frames do not affect world");
    passed("C-earlier-later-unknown-retry");
    return;
    }
    if (selected == "D-start") return;

    const auto valid = event("down", 9, 1, 1, 60, 70);
    auto verify_bad = [&](const char* name, const std::string& wire) {
        if (selected != name) return;
        const auto before = position(runtime);
        const auto status = abi_bytes(wire, gg_game_touch_pointers);
        std::cout << "OBS " << name << " status=" << status << std::endl;
        step(runtime);
        const auto after = position(runtime);
        const bool unchanged = near(after, before);
        std::cout << "OBS " << name << " status=" << status << " unchanged=" << unchanged
                  << " before=(" << before.x << "," << before.y << ") after=(" << after.x << "," << after.y << ")\n";
        check(status == -1 && unchanged, std::string(name) + " expected -1 and unchanged world; actual status=" +
              std::to_string(status) + " unchanged=" + (unchanged ? "true" : "false"));
        passed(name);
    };
    auto bad = event("move", 9, 1, 2, 80, 90); bad["x"] = nullptr;
    verify_bad("A-nonfinite", batch(runtime, {valid, bad}).dump());
    bad = event("move", 9, 1, 2, 80, 90); bad["phase"] = "hover";
    verify_bad("A-phase", batch(runtime, {valid, bad}).dump());
    bad = event("move", 9, 1, 2, 80, 90); bad.erase("x");
    verify_bad("A-missing", batch(runtime, {valid, bad}).dump());
    bad = event("move", 9, 1, 2, 80, 90); bad["extra"] = 1;
    verify_bad("A-extra", batch(runtime, {valid, bad}).dump());
    bad = event("move", 9, 1, 2, 80, 90); bad["sequence"] = 2;
    verify_bad("A-u64-number", batch(runtime, {valid, bad}).dump());
    bad = event("move", 9, 1, 2, 80, 90); bad["pointerId"] = 9;
    verify_bad("A-pointer-id-number", batch(runtime, {valid, bad}).dump());
    auto overflow_wire = batch(runtime, {valid, bad}).dump();
    const auto number_pos = overflow_wire.find("\"pointerId\":9");
    check(number_pos != std::string::npos, "overflow fixture");
    overflow_wire.replace(number_pos, std::string("\"pointerId\":9").size(), "\"pointerId\":\"9\"");
    const auto x_pos = overflow_wire.rfind("\"x\":80.0");
    check(x_pos != std::string::npos, "nonfinite fixture");
    overflow_wire.replace(x_pos, std::string("\"x\":80.0").size(), "\"x\":1e999");
    verify_bad("A-number-overflow", overflow_wire);
    verify_bad("A-empty", batch(runtime, {}).dump());
    std::vector<Json> rows(65, valid);
    verify_bad("A-65", batch(runtime, rows).dump());
    verify_bad("A-json", "{");
    verify_bad("A-oversize", std::string(262145, ' '));
    if (selected == "A-null-zero") {
    check(gg_game_touch_pointers(nullptr, 1) == -1, "A-null");
    auto* mem = gg_game_alloc(1); check(mem != nullptr, "alloc for zero size");
    check(gg_game_touch_pointers(mem, 0) == -1, "A-zero"); gg_game_free(mem);
    const auto untouched = position(runtime); step(runtime); expect(runtime, untouched, "null and zero unchanged");
    passed("A-null-zero");
    }
    if (selected.rfind("A-", 0) == 0) return;
    if (selected == "B-events") {

    // 过期及无效序列只丢弃对应事件，当前接触的有效 move 必须按序应用。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 20, 10, 1, 60, 70)})) == 0, "B down");
    step(runtime);
    auto before = position(runtime);
    check(touch(gg_game_touch_pointers, batch(runtime, {
        event("move", 20, 10, 2, 300, 300, "9"), event("move", 20, 9, 3, 300, 300),
        event("move", 20, 10, 1, 300, 300), event("move", 99, 11, 1, 300, 300),
        event("up", 99, 11, 2, 300, 300), event("move", 20, 10, 4, 110, 120)})) == 0, "B mixed accepted");
    step(runtime); expect(runtime, before + world(110, 120), "B valid row applies");
    passed("B-stale-serial-sequence-unknown");
    return;
    }
    if (selected == "E-old") {
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 20, 10, 1, 60, 70)})) == 0, "E old initial down");
    step(runtime);
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "1")) == 0, "cancel generation 1");
    const auto before = position(runtime);
    // 取消只释放已有接触，同代次的新接触使用递增 downSerial 可直接生效。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 21, 12, 1, 60, 70)})) == 0, "E same generation new down accepted");
    const auto projected = world(60, 70);
    step(runtime); expect(runtime, before + projected, "E same generation new down applied");
    passed("E-same-generation-after-cancel");
    return;
    }
    if (selected == "E-same-generation-recovery") {
    // 同代取消后也可呈现运行时已消费的新绘制帧，再使用新接触。
    const auto old_frame = host().drawn;
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 20, 10, 1, 60, 70)})) == 0,
          "E recovery initial down");
    step(runtime);
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "1")) == 0, "E recovery cancel");
    const auto before = position(runtime);
    step(runtime);
    expect(runtime, before, "E recovery cancel clears prior input");
    // reply(false) 先泵入之前入队的 submitted 回执，再取得运行时已消费的帧号。
    reply(false);
    const auto new_frame = host().drawn;
    check(std::stoull(new_frame) > std::stoull(old_frame), "E recovery requires newer drawn frame");
    check(touch(gg_game_touch_frame, frame_packet(runtime, new_frame)) == 0, "E recovery present newer frame");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 22, 13, 1, 20, 20)})) == 0,
          "E recovery new down accepted");
    const auto projected = world(20, 20);
    step(runtime);
    expect(runtime, before + projected, "E recovery new down after newer frame");
    passed("E-same-generation-recovery");
    return;
    }
    if (selected == "E-new") {
    // 新表面前先取消旧代，第二触点须落在 320×180 视口内。
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "1")) == 0, "E cancel old generation");
    reply(false); // 等待最近 submitted 回执由下一次 pump 消费。
    auto next = frame_packet(runtime); next["surfaceGeneration"] = "2";
    check(touch(gg_game_touch_frame, next) == 0, "E present new generation");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 22, 13, 1, 60, 70, "2"), event("down", 23, 14, 1, 20, 20, "2")})) == 0, "E new contacts");
    step(runtime); const auto before = position(runtime);
    check(touch(gg_game_touch_pointers, batch(runtime, {event("up", 22, 13, 2, 60, 70, "2")})) == 0, "E primary up");
    step(runtime); expect(runtime, before + world(20, 20), "E secondary takes over");
    passed("E-generation-and-position-takeover");
    return;
    }

    // 主动触发已定义的模块失败：释放非 ABI 所有的指针，最后执行避免污染前面的测试。
    int foreign = 0; gg_game_free(&foreign);
    check(gg_game_touch_frame(nullptr, 0) == -3, "D failed frame");
    check(gg_game_touch_pointers(nullptr, 0) == -3, "D failed pointers");
    check(gg_game_touch_cancel(nullptr, 0) == -3, "D failed cancel");
    passed("D-module-failed");
}
}

extern "C" void gg_host_bridge(const void* utf8, std::uint32_t bytes) {
    if (probe_reentry) reentry_status = gg_game_touch_frame(nullptr, 0);
    touch_test::host().requests.push_back(gg::parse(std::string(static_cast<const char*>(utf8), bytes)));
    touch_test::host().answered.push_back(0);
}

int main(int argc, char** argv) {
    if (argc == 2) {
        try { run(argv[1]); return 0; }
        catch (const std::exception& error) { std::cerr << "FAIL " << argv[1] << ": " << error.what() << '\n'; return 1; }
    }
    // 每项使用独立进程，避免失败用例留下的触点或模块失败态污染其他用例。
    const char* cases[] = {"D-start", "C-frames", "A-nonfinite", "A-phase", "A-missing", "A-extra",
        "A-u64-number", "A-pointer-id-number", "A-number-overflow", "A-empty", "A-65", "A-json",
        "A-oversize", "A-null-zero", "B-events", "E-old", "E-same-generation-recovery", "E-new", "D-failed"};
    int failed = 0;
    for (const auto* item : cases) {
        const auto command = std::string("\"") + argv[0] + "\" " + item;
        if (std::system(command.c_str()) != 0) ++failed;
    }
    std::cout << "game.touch.batch: " << (sizeof(cases) / sizeof(cases[0]) - failed) << " passed, " << failed << " failed\n";
    return failed ? 1 : 0;
}
