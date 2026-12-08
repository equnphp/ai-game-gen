#include "game_touch_fixture.hpp"

namespace touch_test {
void bridge() {
    sprite_world_test::Fixture fixture;
    // 行为图的 move 动作改由主触点的玩法平面坐标驱动；键盘绑定不参与本向量。
    fixture.manifest["inputMaps"][id(12)]["actions"][id(13)]["bindings"] = Json::array({
        {{"device", "touch"}, {"control", "primary/position/x"}, {"scale", 1}},
        {{"device", "touch"}, {"control", "primary/position/y"}, {"scale", 1}}});
    fixture.manifest["inputMaps"][id(12)]["actions"][id(13)]["family"] = "position";
    const auto runtime = load_runtime(fixture);
    check(answer(host().requests.size() - 1, describe_data()) == 0, "describe reply queued");
    reply();         // configure
    reply();         // texture.load
    reply(false);    // 首帧请求在途，宿主尚未绘制
    const auto pending_frame = text(host().requests.back().at("params").at("frameId"));
    check(host().requests.back().at("method") == "render.frame.submit", "first frame request in flight");
    check(gg_game_touch_bridge() == 1, "touch bridge capability");
    check(touch(gg_game_touch_frame, frame_packet(runtime, pending_frame)) == -5, "undrawn frame rejected");
    check(touch(gg_game_touch_frame, frame_packet(id(7777), pending_frame)) == -2, "unknown runtime rejected");
    // 首帧呈现前实例仍在 LOADING：帧入口报“未绘制”，触点入口报“实例不可用”，都不产生世界输入。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 5, 1, 1, 60, 70)})) == -2,
          "pointer before the first frame does not reach a world input");
    reply();         // 首帧回执 submitted 入队
    reply();         // 下一次 pump 消费该回执，实例进入 READY
    check(submit(read_request(runtime)).at("data").at("state") == "READY", "ready after first frame");
    check(submit(request("runtime.start", {{"runtimeId", runtime}})).at("ok") == true, "start");

    auto invalid = frame_packet(runtime);
    invalid["schema"] = "gg-game-touch-frame/2";
    check(touch(gg_game_touch_frame, invalid) == -1, "unknown schema rejected");
    invalid = frame_packet(runtime); invalid["extra"] = 1;
    check(touch(gg_game_touch_frame, invalid) == -1, "unknown key rejected");
    invalid = frame_packet(runtime); invalid["surfaceGeneration"] = "0";
    check(touch(gg_game_touch_frame, invalid) == -1, "zero surface rejected");
    invalid = frame_packet(runtime); invalid["surfaceToLocal"] = {{"a", 0}, {"b", 0}, {"c", 0}, {"d", 0}, {"tx", 0}, {"ty", 0}};
    check(touch(gg_game_touch_frame, invalid) == -1, "singular surface transform rejected");
    check(touch(gg_game_touch_frame, frame_packet(runtime, "18446744073709551616")) == -1, "u64 overflow rejected");
    check(touch(gg_game_touch_pointers, batch(runtime, {})) == -1, "empty batch rejected");
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "0")) == -1, "zero surface cancel rejected");

    const auto initial_touch_frame = host().drawn;
    check(touch(gg_game_touch_frame, frame_packet(runtime)) == 0, "drawn frame presented");
    step(runtime);
    expect(runtime, {0, 0}, "no contact does not translate");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 5, 1, 1, 60, 70)})) == 0, "pointer down");
    expect(runtime, {0, 0}, "input applies on the next fixed step only");
    step(runtime);
    expect(runtime, world(60, 70), "viewport contact reaches the game plane");
    check(near(world(60, 70), {-25, 15}), "plane is the fixture camera inverse projection");
    step(runtime);
    expect(runtime, world(60, 70) + world(60, 70), "held contact keeps translating");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("move", 5, 1, 2, 160, 170)})) == 0, "pointer move");
    step(runtime);
    expect(runtime, world(60, 70) + world(60, 70) + world(160, 170), "moved contact uses its latest point");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("up", 5, 1, 3, 300, 300)})) == 0, "pointer up");
    step(runtime);
    const auto held = world(60, 70) + world(60, 70) + world(160, 170) + world(160, 170);
    expect(runtime, held, "released contact keeps the last plane position");
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "2")) == 0, "stale surface cancel is a no-op");
    step(runtime);
    expect(runtime, held + world(160, 170), "stale cancel does not reset the contact");
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "1")) == 0, "surface cancel");
    step(runtime);
    const auto reset = held + world(160, 170);
    expect(runtime, reset, "surface cancel resets the retained position");
    // 当前代已退役；消费新绘制帧后重新呈现，才能继续检验后续批处理。
    reply(false);
    check(std::stoull(host().drawn) > std::stoull(initial_touch_frame), "newer frame after cancel");
    check(touch(gg_game_touch_frame, frame_packet(runtime)) == 0, "present newer frame after cancel");

    // 一个接触批整批校验：任一行无效则整批不应用，前面的有效行也不生效。
    const Json bad = {{"surfaceGeneration", "1"}, {"pointerId", "6"}, {"downSerial", "2"}, {"sequence", "2"},
                      {"phase", "move"}, {"x", nullptr}, {"y", 70}};
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 6, 2, 1, 60, 70), bad})) == -1,
          "batch with an invalid row rejected");
    step(runtime);
    expect(runtime, reset, "rejected batch leaves input untouched");
    // down 与 move 同批提交，固定步只取样批处理后的最终状态。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 6, 2, 1, 60, 70), event("move", 6, 2, 2, 110, 120)})) == 0,
          "down and move in one batch");
    step(runtime);
    expect(runtime, reset + world(110, 120), "batch applies its final contact state once");
    // 过期表面的事件按合同丢弃，同批里的当前表面事件照常生效。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("move", 6, 2, 3, 300, 300, "9"), event("move", 6, 2, 4, 160, 170)})) == 0,
          "stale surface event dropped with its batch accepted");
    step(runtime);
    expect(runtime, reset + world(110, 120) + world(160, 170), "current surface event in the same batch applies");
    // 第二根手指落在主视口不抢占主触点；主触点离开后由它接替。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 7, 3, 1, 20, 20)})) == 0, "second pointer down");
    step(runtime);
    const auto before_takeover = reset + world(110, 120) + world(160, 170) + world(160, 170);
    expect(runtime, before_takeover, "second pointer does not take over the primary contact");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("up", 6, 2, 5, 160, 170)})) == 0, "primary pointer up");
    step(runtime);
    expect(runtime, before_takeover + world(20, 20), "remaining pointer takes over the primary contact");
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "1")) == 0, "final cancel");
    const auto final = before_takeover + world(20, 20);
    step(runtime);
    expect(runtime, final, "cancel releases every contact");
    check(!(gg_game_pump_flags() & 4), "module stays healthy after rejected touch packets");
}
} // namespace touch_test

extern "C" void gg_host_bridge(const void* utf8, std::uint32_t bytes) {
    touch_test::host().requests.push_back(gg::parse(std::string(static_cast<const char*>(utf8), bytes)));
    touch_test::host().answered.push_back(0);
}

int main() {
    try {
        touch_test::bridge();
        std::cout << "game.touch.bridge passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
