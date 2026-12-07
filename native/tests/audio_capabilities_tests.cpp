// 音频开发档的包层能力声明：无图、普通 Graph1、含 AUDIO_PLAY、故意缺能力四种回执。
#include "artifact/audio/wav_compile.hpp"
#include "engine/graph.hpp"
#include "engine/runner.hpp"
#include "tools/audio-dev/bundle.hpp"
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <map>
#include <set>
#include <stdexcept>
#include <string>

using namespace gg;
namespace fs = std::filesystem;
namespace {
void check(bool condition, const std::string& message) {
    if (!condition) throw std::runtime_error(message);
}

std::string read(const fs::path& path) {
    std::ifstream file(path, std::ios::binary);
    if (!file) throw std::runtime_error("missing fixture " + path.string());
    return {std::istreambuf_iterator<char>(file), {}};
}

Json node(const char* type, Json parameters) {
    return {{"type", type}, {"typeVersion", 1}, {"parameters", std::move(parameters)}, {"position", {{"x", 0}, {"y", 0}}}};
}

Json edge(const char* kind, const char* from, const char* from_port, const char* to, const char* to_port) {
    return {{"kind", kind}, {"from", {{"node", from}, {"port", from_port}}},
            {"to", {{"node", to}, {"port", to_port}}}};
}

// 作者图里的子对象引用：组件或图变量，作用域是所属文档。
Json reference(const std::string& id, const char* type, const std::string& scope) {
    return {{"type", "subobject"}, {"value", {{"kind", "subobject"}, {"id", id}, {"type", type}, {"scopeDocumentId", scope}}}};
}

struct Compiled {
    audio_dev::Graph graph;
    std::set<std::string> capabilities;
};

// 编译一条行为图并逐块校验，得到挂包所需的图和已验证能力。
Compiled compile(const Json& body, const std::string& document, const std::string& version, const std::string& build,
                  const std::string& component) {
    const auto program = compiler::compile_graph({document, version, 1, body}, {audio_dev::profile, build, 60, {}});
    const auto verified = runtime::verify_ir(program.ir, audio_dev::profile);
    return {{document, version, program.ir_hash, program.execution_hash, "onTick", component, program.ir},
        {verified.required_capabilities().begin(), verified.required_capabilities().end()}};
}

// 按运行时口径核对整包：返回空串表示通过，否则返回错误码。
std::string verdict(const Json& manifest, const Json& packaged, const std::string& profile_hash) {
    try {
        (void)contracts::check_bundle_profile(manifest, audio_dev::profile, profile_hash);
        const auto blocks = packaged.at("blocks").get<std::map<std::string, std::string>>();
        runtime::WorldRunner linked(random_uuid(), manifest, blocks, audio_dev::profile, profile_hash);
        return {};
    } catch (const Error& error) {
        return error.code;
    }
}

// 通过时返回空串；失败时把运行时错误码带进断言信息。
void accepted(const Json& manifest, const Json& packaged, const std::string& profile_hash, const std::string& what) {
    const auto code = verdict(manifest, packaged, profile_hash);
    check(code.empty(), what + ": " + code);
}
}

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    // 失败时带上阶段名，便于定位是哪一步的输入被拒。
    const char* stage = "cook";
    try {
        const fs::path vectors = argv[1];
        const auto build = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
        // 包的运行档身份必须是本构建计算的音频开发档哈希；cooker 预像里的 profileHash 是另一回事。
        const auto profile_hash = contracts::audio_profile_hash();
        check(!profile_hash.empty(), "audio dev profile hash is compiled in");
        const auto wav = read(vectors / "golden.wav");
        const auto metadata = read(vectors / "golden.metadata.json");
        const runtime::WavCookSource origin{"81100000-0000-4000-8000-0000000000a1", "81100000-0000-4000-8000-0000000000a2",
            hash(wav), hash(metadata), metadata};
        const auto cook = runtime::cook_whole_wav(build, profile_hash, origin, wav);
        stage = "no graph";
        auto package = [&](const std::vector<audio_dev::Graph>& graphs, Json required) {
            return audio_dev::build_bundle(cook, origin, wav, false, build, profile_hash, graphs, std::move(required));
        };
        // 1. 无图：只声明音频 IO。
        const auto plain = package({}, artifact::audio_wav::required_capabilities({}));
        check(plain.at("manifest").at("requiredCapabilities") == Json::array({"audio.io.v1"}), "no graph declares only audio io");
        accepted(plain.at("manifest"), plain, profile_hash, "no graph bundle is accepted");
        // 2. 普通 Graph1：每拍写一个变量，没有任何音频指令。
        // 节点、连线与变量都用 UUID 作标识，和作者文档的标识规则一致。
        const std::string tick = "81100000-0000-4000-8000-000000000011", count = "81100000-0000-4000-8000-000000000012";
        const std::string variable = "81100000-0000-4000-8000-000000000031", counter = "81100000-0000-4000-8000-000000000041";
        // 图文档 Schema：入口事件固定四项，另需 extensions 对象。
        const Json entries = {{"onStart", nullptr}, {"onTick", tick}, {"onInput", nullptr}, {"onSignal", nullptr}};
        const Json quiet = {{"name", "quiet"}, {"graphType", "behavior"}, {"entries", entries}, {"extensions", Json::object()},
            {"variables", {{variable, {{"name", "count"}, {"value", {{"type", "i32"}, {"value", 0}}}, {"mutable", true}}}}},
            {"nodes", {{tick, node("event.tick", Json::object())},
                       {count, node("variable.write", {{"variableId", reference(variable, "graph.variable", counter)}})}}},
            {"edges", {{"81100000-0000-4000-8000-000000000021", edge("exec", tick.c_str(), "next", count.c_str(), "in")},
                       {"81100000-0000-4000-8000-000000000022", edge("data", tick.c_str(), "tick", count.c_str(), "value")}}}};
        stage = "plain graph compile";
        const auto first = compile(quiet, counter, "81100000-0000-4000-8000-000000000051", build, "81100000-0000-4000-8000-000000000061");
        check(first.capabilities == std::set<std::string>{"graph1.base.v1"}, "plain graph derives graph1 only");
        const Json expected_quiet = Json::array({"audio.io.v1", "graph1.base.v1"});
        check(artifact::audio_wav::required_capabilities(first.capabilities) == expected_quiet, "plain graph capabilities merge in order");
        stage = "plain graph bundle";
        const auto quiet_bundle = package({first.graph}, expected_quiet);
        accepted(quiet_bundle.at("manifest"), quiet_bundle, profile_hash, "plain graph bundle is accepted");
        // 3. 含 AUDIO_PLAY：已验证能力里必须出现 audio.source.play.v1，包层声明同步带上。
        const std::string playing = "81100000-0000-4000-8000-000000000042";
        const Json loud = {{"name", "loud"}, {"graphType", "behavior"}, {"entries", entries}, {"extensions", Json::object()}, {"variables", Json::object()},
            {"nodes", {{tick, node("event.tick", Json::object())},
                       {"81100000-0000-4000-8000-000000000013", node("entity.self", Json::object())},
                       {"81100000-0000-4000-8000-000000000014", node("audio.play", {{"componentId", reference(audio_dev::source_id, "audio.source", audio_dev::scene_id)}})}}},
            {"edges", {{"81100000-0000-4000-8000-000000000023", edge("exec", tick.c_str(), "next", "81100000-0000-4000-8000-000000000014", "in")},
                       {"81100000-0000-4000-8000-000000000024", edge("data", "81100000-0000-4000-8000-000000000013", "value", "81100000-0000-4000-8000-000000000014", "entity")}}}};
        stage = "audio play compile";
        const auto second = compile(loud, playing, "81100000-0000-4000-8000-000000000052", build, "81100000-0000-4000-8000-000000000062");
        check(second.capabilities == std::set<std::string>{"audio.source.play.v1", "graph1.base.v1"}, "audio play derives its capability");
        const Json expected_loud = Json::array({"audio.io.v1", "audio.source.play.v1", "graph1.base.v1"});
        check(artifact::audio_wav::required_capabilities(second.capabilities) == expected_loud, "audio play capabilities merge in order");
        stage = "audio play bundle";
        const auto loud_bundle = package({second.graph}, expected_loud);
        accepted(loud_bundle.at("manifest"), loud_bundle, profile_hash, "audio play bundle is accepted");
        // 4. 故意缺能力：声明里去掉 audio.source.play.v1，运行时必须拒绝。
        stage = "missing capability";
        const auto missing = package({second.graph}, Json::array({"audio.io.v1", "graph1.base.v1"}));
        check(verdict(missing.at("manifest"), missing, profile_hash) == "BUNDLE_CAPABILITY_MISMATCH", "missing capability is rejected");
        std::cout << "audio capabilities ok\n";
        return 0;
    } catch (const Error& error) {
        std::cerr << stage << ": " << error.code << '\n';
        return 1;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
