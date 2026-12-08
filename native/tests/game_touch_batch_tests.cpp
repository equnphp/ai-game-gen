// 触控桥失败路径回归（占位）：由测试员会话填写批内中途无效事件、过期表面、帧未绘制与取消等用例。
// 与 game_touch_tests.cpp 共用真实 abi.cpp/identity.cpp，只通过 gg_game_touch_* 与 gg_host_bridge 驱动。
#include <cstdint>

// 宿主替身：abi.cpp 经此回传发给宿主的报文，占位实现只计数，不回应任何请求。
extern "C" void gg_host_bridge(const void* /*utf8*/, std::uint32_t /*bytes*/) {}

int main() { return 0; }