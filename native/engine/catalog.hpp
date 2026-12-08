// 编译器与运行时读取同一份不可变指令/节点合同，避免各自维护目录摘要。
#pragma once
#include "core/schema/value.hpp"
#include <set>
namespace gg::contracts {
const Json& graph_nodes();
const Json& graph_ir();
const Json& graph_ir_1_3();
const Json& graph2_nodes();
const Json& graph2_compile_schema();
std::string graph2_nodes_hash();
const Json& runtime_bundle_1_1();
const Json& sprite_host_schema();
// WebAudio 的 Host IO 校验使用冻结回复和事件投影。
const Json& audio_host_schema();
// ST01 的保留配置由当前编译目标决定，不能借用另一台宿主的预览身份。
bool native_st01_profile(const std::string& profile);
// 两种装载入口都先按已选运行配置限定包格式，再核该格式的图目录。
enum class BundleProfile { graph1, mixed_st01, sprite_png, physics_dev, audio_dev, sprite_anim_dev, webaudio_dev };
std::string physics_profile_hash();
// 私有音频开发组合的身份；未启用该开发选项时为空。
std::string audio_profile_hash();
// derived_ir_capabilities：逐块校验后的 IR 派生能力并集（世界装载层口径）。
// WebAudio 开发档据此把包层声明精确强制为并集 ∪ {audio.io.v1, host.io.1.1}；
// 空指针表示 IR 内容尚不可见（如 loader 只核 manifest 阶段），目录只收紧 manifest 可推导的声明形状。
BundleProfile check_bundle_profile(const Json& bundle,const std::string& profile,const std::string& profile_hash,
    const std::set<std::string>* derived_ir_capabilities=nullptr);
// 编入运行库的精灵动画轨道注册的规范摘要，供装载时核对动画计划的 trackRegistryHash。
std::string animation_track_registry_hash();
// 精灵动画开发档的 profileHash；没有安装绑定时为空。
std::string sprite_anim_profile_hash();
const Json& runtime_bundle();
const Json& runtime_resources();
const Json& runtime_port(const std::string& protocol_version);
std::string graph_nodes_hash();
std::string graph_ir_hash();
}
