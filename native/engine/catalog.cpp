// 合同来自构建时嵌入资源，游戏包不能用项目文件替换验证器的指令定义。
#include "engine/catalog.hpp"
#include "contracts.hpp"
namespace gg::contracts {
// 编译、校验和装载选用同一份冻结目录；作者图的编译子集只嵌入原生编译器。
const Json& graph_ir_1_3() {static const auto value=parse(graph_ir_13_json,1048576);return value;}
const Json& graph2_nodes() {static const auto value=parse(graph2_catalog_json,1048576);return value;}
std::string graph2_nodes_hash() {static const auto value=hash(graph2_nodes().dump());return value;}
const Json& runtime_bundle_1_1() {static const auto value=parse(bundle_11_json,1048576);return value;}
#ifdef GG_HAS_GRAPH2_AUTHOR_SCHEMA
const Json& graph2_compile_schema() {static const auto value=parse(graph2_compile_json,1048576);return value;}
#endif
const Json& graph_nodes() {static const auto value=parse(graph_node_catalog,1048576);return value;}
const Json& graph_ir() {static const auto value=parse(graph_ir_schema,1048576);return value;}
const Json& runtime_bundle() {static const auto value=parse(runtime_bundle_schema,1048576);return value;}
const Json& runtime_resources() {static const auto value=parse(runtime_host_resource_schema,1048576);return value;}
const Json& runtime_port(const std::string& version) {
    if(version=="1.0"){static const auto value=parse(runtime_port_1_0_schema,2097152);return value;}
    require(version=="1.1","PROTOCOL_VERSION_UNSUPPORTED");static const auto value=parse(runtime_port_1_1_schema,2097152);return value;
}
std::string graph_nodes_hash() {static const auto value=hash(graph_nodes().dump());return value;}
std::string graph_ir_hash() {static const auto value=hash(graph_ir().dump());return value;}
bool native_st01_profile(const std::string& profile) {
    if(!profile.starts_with("gg-native-st01-preview-"))return false;
#if defined(_WIN32) && defined(__aarch64__)
    constexpr auto expected="gg-native-st01-preview-windows-arm64-1";
#elif defined(_WIN32) && defined(__x86_64__)
    constexpr auto expected="gg-native-st01-preview-1";
#elif defined(__linux__) && !defined(__ANDROID__) && defined(__aarch64__)
    constexpr auto expected="gg-native-st01-preview-linux-arm64-1";
#elif defined(__linux__) && !defined(__ANDROID__) && defined(__x86_64__)
    constexpr auto expected="gg-native-st01-preview-linux-x64-1";
#else
    constexpr auto expected="";
#endif
    require(profile==expected,"BUNDLE_PROFILE_MISMATCH");return true;
}
bool check_bundle_profile(const Json& bundle,const std::string& profile,const std::string& profile_hash) {
    require(bundle.is_object() && bundle.contains("bundleFormat"),"INVALID_MESSAGE");
    const bool mixed=native_st01_profile(profile);
    require(bundle.at("bundleFormat")==(mixed?"gg-runtime-bundle-1.1":"gg-runtime-bundle-1"),"BUNDLE_PROFILE_MISMATCH");
    schema_check(bundle,mixed?runtime_bundle_1_1():runtime_bundle());
    require(content_hash(profile_hash) && bundle.at("runtimeProfileId")==profile &&
        bundle.at("runtimeProfileHash")==profile_hash && bundle.at("catalogHash")==
        (mixed?graph2_nodes_hash():graph_nodes_hash()),"BUNDLE_PROFILE_MISMATCH");
    return mixed;
}
}
