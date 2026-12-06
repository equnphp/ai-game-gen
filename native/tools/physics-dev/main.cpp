// 只读 Core 固定快照及其原始注册表，开发专用 lowering 和 RuntimePort 驱动。
#include "core/storage/sqlite/repository.hpp"
#include "engine/catalog.hpp"
#include "engine/port.hpp"
#include "platform/platform.hpp"
#include <algorithm>
#include <cmath>
#include <deque>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <map>

namespace {
using namespace gg;
using namespace gg::runtime;
namespace fs = std::filesystem;
constexpr auto profile = "gg-native-physics-box2d-dev-1";
constexpr auto public_e = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
constexpr auto legacy_a = "sha256:4f092310d60ece922e68d4d52c62160d74088fa0dbd9e78803bbfc921f386e79";

std::string read(const fs::path& path, std::uintmax_t maximum) {
    require(fs::is_regular_file(path) && fs::file_size(path) <= maximum, "DEV_INPUT_INVALID");
    std::ifstream file(path, std::ios::binary);
    require(bool(file), "DEV_INPUT_OPEN");
    return {std::istreambuf_iterator<char>(file), {}};
}

void write(const fs::path& path, std::string_view bytes) {
    std::ofstream file(path, std::ios::binary);
    file.exceptions(std::ios::badbit | std::ios::failbit);
    file.write(bytes.data(), bytes.size());
}

Json no_items() { return Json::array(); }
Json xy(double x, double y) { return {{"x",x},{"y",y}}; }

struct Source {
    Json bundle, closure;
    std::string dynamic, floor;
};

Source lower(const Json& request, const std::string& profile_hash, const std::string& compiler_id) {
    RootGrant root(text(request.at("projectRootUtf8")));
    auto location = root.current_project_read_only();
    auto fence = location->maintenance_fence(false);
    Store store;
    store.open(location->database, false, true);
    store.verify_structure();
    Transaction transaction(store, Transaction::Access::read);
    SnapshotReadPort snapshot(store, request.at("snapshot"), text(request.at("consumerId")),
                              [&]{location->verify();});
    const auto& registry = snapshot.reference().at("schemaCatalogHash");
    require(registry == legacy_a || registry == public_e, "DEV_SOURCE_REGISTRY");
    require(snapshot.purpose()=="game_export","DEV_SOURCE_PURPOSE");
    const auto scene_id = text(request.at("sceneId"));
    const auto settings_id = text(store.scalar("SELECT settings_document_id FROM project WHERE singleton=1"));
    const auto& state = snapshot.state();
    require(state.documents.contains(scene_id) && state.documents.contains(settings_id), "DEV_SOURCE_NOT_FOUND");
    const auto& saved_scene = state.documents.at(scene_id);
    const auto& saved_settings = state.documents.at(settings_id);
    require(saved_scene.kind == "scene" && saved_scene.schema == 2 && saved_settings.kind == "project.settings"
            && saved_settings.schema == 2, "DEV_SOURCE_SCHEMA");
    const auto scene = parse(snapshot.document_bytes(scene_id));
    const auto settings = parse(snapshot.document_bytes(settings_id));
    require(settings.at("entryGraphs").empty(), "DEV_SOURCE_GRAPH_UNSUPPORTED");
    const auto hertz = settings.at("fixedStepHz").get<unsigned>();
    const auto units = settings.at("unitsPerMeter").get<double>();
    require((hertz==30 || hertz==60 || hertz==120) && std::isfinite(units) && units>0 && units<=100000,
            "DEV_SOURCE_PHYSICS_UNITS");
    for (const auto& [id, doc] : state.documents) {
        require(doc.kind != "scene.runtime" && doc.kind != "physics.rules" && doc.kind != "physics.material",
                "DEV_CUSTOM_PHYSICS_UNSUPPORTED");
    }
    Json entities = Json::object(), camera = nullptr;
    Source result;
    unsigned ordinal = 0;
    for (const auto& [id, entity] : scene.at("entities").items()) {
        auto transform = entity.at("transform");
        transform["rotationRadians"] = transform.at("rotation").get<double>() * (std::acos(-1.)/180.);
        transform.erase("rotation");
        Json components = Json::object();
        bool body=false, collider=false;
        for (const auto& [key, component] : entity.at("components").items()) {
            const auto type = text(component.at("type"));
            if (!component.at("enabled").get<bool>()) continue;
            require(component.at("schemaVersion")==1, "DEV_COMPONENT_VERSION");
            const auto& data = component.at("data");
            if (type == "camera2d") {
                if (data.at("main").get<bool>()) {
                    require(camera.is_null(), "CAMERA_MAIN_AMBIGUOUS");
                    camera = {{"entityId",id},{"componentId",key}};
                }
            } else if (type == "physics.body2d") {
                require(!body && data.at("mode") == "dynamic" && result.dynamic.empty(), "DEV_BODY_SUBSET");
                body=true;
                result.dynamic=id;
            } else if (type == "physics.collider2d") {
                require(!collider && data.at("shape")=="box" && data.at("material").is_null()
                        && !data.at("sensor").get<bool>(), "DEV_COLLIDER_SUBSET");
                collider=true;
            } else throw Error("DEV_COMPONENT_UNSUPPORTED");
            components[key] = component;
        }
        if (!body && collider) {
            require(result.floor.empty(), "DEV_MULTIPLE_STATIC_FLOORS");
            result.floor=id;
        }
        require(!body || collider, "DEV_DYNAMIC_COLLIDER_MISSING");
        entities[id] = {{"parentId",entity.at("parentId")}, {"scheduleOrdinal",ordinal++},
            {"transform",std::move(transform)},{"spatial",entity.at("spatial")},{"components",std::move(components)}};
    }
    require(!camera.is_null() && !result.dynamic.empty() && !result.floor.empty(), "DEV_SCENE_SUBSET");
    Json pairs = Json::array();
    for (unsigned a=0;a<32;++a) for (unsigned b=a;b<32;++b) {
        pairs.push_back(std::to_string(a)+":"+std::to_string(b));
    }
    result.bundle = {
        {"bundleFormat","gg-runtime-bundle-1.2"},{"capabilitySet","scene2-media-physics-1"},
        {"unitsVersion","gg-plane-down-radian-runtime-1"},{"compilerBuild",compiler_id},
        {"catalogHash",contracts::graph_nodes_hash()},{"schemaCatalogHash",registry},{"runtimeProfileId",profile},
        {"runtimeProfileHash",profile_hash},{"fixedStepHz",hertz},{"unitsPerMeter",units},{"entrySceneId",scene_id},
        {"inputPolicy","gg-action-state-1"},{"requiredCapabilities",{"physics.box2d.core.v1"}},
        {"graphs",no_items()},{"blocks",no_items()},{"assets",no_items()},{"inputMaps",Json::object()},
        {"scene",{{"documentId",scene_id},{"planes",scene.at("planes")},{"entities",entities},{"activeCamera",camera}}},
        {"render",{{"profileId","gg-webgl1-quad80-1"},{"clearColor","#000000ff"},{"textures",no_items()},{"bindings",no_items()}}},
        {"audio",{{"profileId","gg-audio-io-1"},{"buffers",no_items()},{"sources",no_items()},{"buses",no_items()},
                  {"masterBusId","master"},{"listenerEntityId",nullptr}}},
        {"physics",{{"profileId","gg-box2d-3.1.1-scalar-1"},{"gravityAuthorUnitsPerSecondSquared",xy(0,9.80665*units)},
                    {"substeps",4},{"maxLinearSpeedMetersPerSecond",200},{"heightPolicy","interval_intersection_closed"},
                    {"categoryPairs",pairs},{"materials",no_items()},{"contactEnterDistanceMeters",0.005},
                    {"contactExitDistanceMeters",0.01},{"maxBodies",10000},{"maxShapes",40000},{"maxPairs",8192}}},
    };
    result.closure={{"snapshot",snapshot.reference()},{"snapshotManifestSha256",hash(snapshot.manifest_raw())},
        {"documents",{{{"id",scene_id},{"version",saved_scene.version},{"hash",saved_scene.content_hash}},
                      {{"id",settings_id},{"version",saved_settings.version},{"hash",saved_settings.content_hash}}}},
        {"compilerBuild",compiler_id},{"dynamicEntity",result.dynamic},{"floorEntity",result.floor}};
    return result;
}

std::string base64(std::string_view raw) {
    constexpr std::string_view table="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string output;
    output.reserve((raw.size()+2)/3*4);
    for (std::size_t i=0;i<raw.size();i+=3) {
        const unsigned first=static_cast<unsigned char>(raw[i]);
        const unsigned second=i+1<raw.size()?static_cast<unsigned char>(raw[i+1]):0;
        const unsigned third=i+2<raw.size()?static_cast<unsigned char>(raw[i+2]):0;
        output += table[first>>2];
        output += table[((first&3)<<4)|(second>>4)];
        output += i+1<raw.size()?table[((second&15)<<2)|(third>>6)]:'=';
        output += i+2<raw.size()?table[third&63]:'=';
    }
    return output;
}

class Run {
    std::deque<Json> pending_;
    std::map<std::string,std::string> contents_;
    RuntimePort port_;
public:
    Json evidence=Json::array();
    Json resources=Json::array();
    explicit Run(const std::string& profile_hash, const std::string& build)
        :port_({random_uuid(),profile,profile_hash,build,"native",true,random_uuid,
                [this](const Json& request){pending_.push_back(request);}}) {}
    void register_file(const fs::path& file) {
        auto bytes=read(file,8*1024*1024);
        contents_.emplace(hash(bytes),std::move(bytes));
    }
    Json call(const std::string& method, const Json& params) {
        const Json request={{"protocolVersion","1.1"},{"requestId",random_uuid()},{"method",method},{"params",params}};
        const auto reply=parse(port_.submit(request.dump()));
        evidence.push_back({{"request",request},{"reply",reply}});
        if (!reply.at("ok").get<bool>()) throw Error(text(reply.at("error").at("code")));
        return reply.at("data");
    }
    unsigned pump(double elapsed) {
        const auto completed=port_.advance(elapsed,1);
        while (!pending_.empty()) {
            const auto request=std::move(pending_.front());
            pending_.pop_front();
            const auto& p=request.at("params");
            require(request.at("method")=="resource.read","DEV_RESOURCE_METHOD");
            const auto& content=contents_.at(text(p.at("hash")));
            const auto offset=runtime_u64(p.at("offset"));
            require(offset<=content.size(),"DEV_RESOURCE_OFFSET");
            // 使用真实受控文件块，小页还覆盖了多次连续资源读。
            const auto count=std::min<std::uint64_t>({p.at("maxBytes").get<unsigned>(),content.size()-offset,4096});
            const auto bytes=std::string_view(content).substr(offset,count);
            const Json reply={{"protocolVersion","1.0"},{"runtimeId",request.at("runtimeId")},{"epoch",request.at("epoch")},
                {"requestId",request.at("requestId")},{"ok",true},{"data",{{"offset",p.at("offset")},{"decodedBytes",count},
                    {"base64",base64(bytes)},{"eof",offset+count==content.size()}}}};
            require(port_.accepts_completion(reply),"DEV_RESOURCE_RECEIPT_STALE");
            port_.resource_complete(reply);
            resources.push_back({{"request",request},{"bytes",count},{"rawSha256",hash(bytes)}});
        }
        return completed;
    }
    Json frame(const std::string& id) {
        return call("runtime.read",{{"runtimeId",id},{"afterEntityId",nullptr},{"readFrameId",nullptr},
            {"readSnapshotTick",nullptr},{"limit",100}});
    }
    const WorldRunner& world(const std::string& id) const {return port_.published_world(id);}
};

engine::Vec2 position(const Json& frame, const std::string& entity) {
    for (const auto& row:frame.at("entities")) if (row.at("id")==entity) {
        const auto& point=row.at("worldPosition");
        return {point.at("x"),point.at("y")};
    }
    throw Error("DEV_ENTITY_MISSING");
}

void run(const Source& source, const fs::path& out, const std::string& profile_hash) {
    const auto& bundle=source.bundle;
    require(contracts::check_bundle_profile(bundle,profile,profile_hash)==contracts::BundleProfile::physics_dev,
            "DEV_PHYSICS_PROFILE");
    const auto manifest=out/"manifest.json";
    const auto bytes=bundle.dump();
    const auto digest=hash(bytes);
    write(manifest,bytes);
    write(out/"source-closure.json",source.closure.dump(2));
    const Json artifact={{"artifactId",random_uuid()},{"kind","runtime_bundle"},{"contentHash",digest},
        {"manifestHash",digest},{"bytes",std::to_string(bytes.size())}};
    write(out/"artifact-ref.json",artifact.dump(2));
    Run actor(profile_hash,"gg-native-physics-box2d-dev-"+profile_hash.substr(7,16));
    actor.register_file(manifest);
    try {
        auto described=actor.call("runtime.describe",Json::object());
        require(described.at("profiles").at(0).at("hash")==profile_hash,"DEV_DESCRIBE_PROFILE");
        const auto create=actor.call("runtime.create",{{"bundle",artifact},{"profileId",profile},{"seed","1"}});
        const auto id=text(create.at("runtimeId"));
        Json initial;
        for (unsigned i=0;i<64;++i) {
            actor.pump(0);
            initial=actor.frame(id);
            if (initial.at("state")=="READY" || initial.at("state")=="FAILED") break;
        }
        if (initial.at("state")!="READY") throw std::runtime_error("DEV_RUNTIME_NOT_READY "+initial.dump());
        const auto at_start=position(initial,source.dynamic);
        const auto floor_start=position(initial,source.floor);
        const auto body_at_start=actor.world(id).physics_body(source.dynamic);
        const auto floor_body=actor.world(id).physics_body(source.floor);
        actor.call("runtime.start",{{"runtimeId",id}});
        actor.pump(0);
        Json samples=Json::array(), contacts=Json::array();
        const auto hz=bundle.at("fixedStepHz").get<unsigned>();
        for (unsigned i=0;i<hz*3;++i) {
            require(actor.pump(1000.0/hz)==1,"DEV_FIXED_STEP_NOT_COMMITTED");
            const auto events=actor.world(id).physics_events(i+1);
            if (!events.empty()) contacts.push_back({{"tick",i+1},{"events",events}});
            if (i==0 || (i+1)%hz==0) {
                const auto frame=actor.frame(id);
                const auto p=position(frame,source.dynamic);
                const auto fixed=position(frame,source.floor);
                require(fixed.x==floor_start.x && fixed.y==floor_start.y,"DEV_FLOOR_MOVED");
                samples.push_back({{"tick",frame.at("tick")},{"dynamic",xy(p.x,p.y)},
                    {"floor",xy(fixed.x,fixed.y)},{"body",actor.world(id).physics_body(source.dynamic)}});
            }
        }
        const auto before_pause=actor.frame(id);
        actor.call("runtime.pause",{{"runtimeId",id}});
        require(actor.pump(1000.0/hz)==0 && actor.frame(id).at("tick")==before_pause.at("tick"),
                "DEV_PAUSE_ADVANCED");
        actor.call("runtime.resume",{{"runtimeId",id}});
        actor.pump(0);
        require(actor.pump(1000.0/hz)==1,"DEV_RESUME_DID_NOT_ADVANCE");
        const auto stopped=actor.call("runtime.stop",{{"runtimeId",id}});
        const auto disposed=actor.call("runtime.dispose",{{"runtimeId",id}});
        require(stopped.at("state")=="STOPPED" && disposed.at("disposed")==true,"DEV_STOP_DISPOSE_FAILED");
        const auto y=samples.back().at("dynamic").at("y").get<double>();
        const auto prior=samples.at(samples.size()-2).at("dynamic").at("y").get<double>();
        require(samples.at(0).at("dynamic").at("y").get<double>()>at_start.y
                && y>at_start.y && y<floor_start.y && std::abs(y-prior)<0.15 && !contacts.empty(),"DEV_PHYSICS_MOTION");
        write(out/"physics-receipt.json",Json{{"profileHash",profile_hash},{"artifact",artifact},
            {"bodyAtStart",body_at_start},{"floorBody",floor_body},{"samples",samples},{"contactDeliveries",contacts},
            {"runtimeStop",stopped},{"runtimeDispose",disposed}}.dump(2));
    } catch (...) {
        write(out/"runtime-replies.json",actor.evidence.dump(2));
        write(out/"resource-reads.json",actor.resources.dump(2));
        throw;
    }
    write(out/"runtime-replies.json",actor.evidence.dump(2));
    write(out/"resource-reads.json",actor.resources.dump(2));
}
}

int main(int argc,char** argv) {
    try {
        require(argc==3,"usage: gg-physics-dev <fixed-snapshot.json> <new-output-directory>");
        const auto request=parse(read(fs::u8path(argv[1]),1024*1024));
        const auto profile_hash=contracts::physics_profile_hash();
        const auto compiler_id="gg-physics-dev-lowerer-"+hash(read(fs::absolute(fs::u8path(argv[0])),64*1024*1024)).substr(7);
        const auto source=lower(request,profile_hash,compiler_id);
        const auto output=fs::u8path(argv[2]);
        require(fs::create_directory(output),"DEV_OUTPUT_ALREADY_EXISTS");
        run(source,output,profile_hash);
        std::cout << (output/"physics-receipt.json").string() << '\n';
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
