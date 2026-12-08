// 固定订阅集合按作者ordinal排序；入口失败只撤销入口，全局失败交换回上一发布帧。
#include "engine/runner.hpp"
#include "engine/sprite_binding.hpp"
#include "engine/catalog.hpp"
#ifdef GG_PHYSICS_DEV
#include "engine/physics_world.hpp"
#endif
#include <algorithm>
#include <cmath>
#include <tuple>

namespace gg::runtime {
class WorldRunner::Impl {
    friend class WorldRunner;
    struct ActionUpdate {Json value;std::uint64_t sequence;InputFamily family;};
    using PlayerActions=std::map<unsigned,std::map<std::string,ActionUpdate>>;
    struct Binding;
    struct Behavior {
        std::string entity,component,controller;
        std::uint32_t ordinal=0;
        std::shared_ptr<const VerifiedProgram> program;
        std::shared_ptr<Binding> binding;
        std::unique_ptr<VMInstance> vm;
        std::map<std::string,engine::Vec2> previous_actions;
        bool started=false;
    };
    struct Signal {std::uint64_t sequence,emit_tick;std::string name;};
    struct Invocation {std::size_t behavior,entry;std::string action;};
    struct Work {
        std::unique_ptr<SceneWorld> previous;
        std::vector<VMCheckpoint> checkpoints;
        std::vector<FrameContext> contexts;
        std::vector<std::size_t> budgets;
        std::vector<Invocation> input_calls;
        std::optional<Invocation> active;
        std::vector<Signal> emitted;
        std::vector<RuntimeCommand> outputs;
        Json diagnostics=Json::array();
        std::size_t world_budget=200000,phase=0,cursor=0,signal_cursor=0,subscriber_cursor=0,deliveries=0;
        std::size_t transform_budget=SceneTransformEntry::tick_budget;
        std::uint64_t signal_sequence=0;
        PlayerActions rpc_actions;
        // 动画播放头随候选提交；回滚时恢复到本步之前的值。
        std::vector<std::pair<std::uint64_t,bool>> animation_heads;
    };
    struct Binding final:VMHost {
        Impl& owner;std::size_t index;
        std::optional<SceneTransformEntry> edit;
        Binding(Impl& value,std::size_t behavior):owner(value),index(behavior){}
        Json bind_reference(const Json& ref)const override {
            const auto kind=text(ref.at("kind")),id=text(ref.at("id")),type=text(ref.at("type"));
            if(kind=="entity")return owner.scene->bind_entity(ref);
            if(kind=="asset")require(owner.assets.contains(id) && owner.assets.at(id)==type,"RUNTIME_INVALID_REFERENCE");
            else if(kind=="document")require(owner.documents.contains(id) && owner.documents.at(id)==type,"RUNTIME_INVALID_REFERENCE");
            else throw Error("CAPABILITY_NOT_IMPLEMENTED");
            return ref;
        }
        engine::Vec2 position(const Json& ref)const override {
            require(edit.has_value(),"ENTRY_STATE_INVALID");
            return edit->position(ref);
        }
        SceneTransformEntry& scene_transforms() override {
            require(edit.has_value(),"ENTRY_STATE_INVALID");
            return *edit;
        }
        bool supports_input(const std::string& action,const std::string& type)const override {
            const auto& behavior=owner.behaviors[index];if(behavior.controller.empty())return false;
            const auto& control=owner.components.at(behavior.controller).at("data");
            const auto map=text(control.at("map").at("id"));const auto& actions=owner.bundle.at("inputMaps").at(map).at("actions");
            return actions.contains(action) && actions.at(action).at("valueType")==type;
        }
        // 音频意图只对该配置已登记的启用音源成立；绑定失败由 VM 按未解析报错。
        bool supports_audio(const std::string& component)const override {
            if(!owner.audible)return false;
            const auto found=owner.components.find(component);
            return found!=owner.components.end() && found->second.at("type")=="audio.source" &&
                found->second.at("enabled")==true;
        }
        void begin_entry()override {
            require(!edit && owner.work!=nullptr,"ENTRY_STATE_INVALID");
            edit.emplace(*owner.scene,owner.work->transform_budget);
        }
        void translate(const Json& ref,engine::Vec2 delta)override {
            require(edit.has_value(),"ENTRY_STATE_INVALID");
            edit->translate(ref,delta);
        }
        void commit_entry(const std::vector<RuntimeCommand>& commands)override {
            require(edit.has_value() && owner.work!=nullptr,"ENTRY_STATE_INVALID");auto& current=*owner.work;
            std::size_t emits=0,plays=0;
            for(const auto& command:commands) {
                if(command.kind==CommandKind::signal_emit)++emits;
                // 音频意图随成功提交的固定步交给宿主；未启用音频的配置保持拒绝。
                if(command.kind==CommandKind::audio_play){require(owner.audible,"CAPABILITY_NOT_IMPLEMENTED");++plays;}
            }
            require(current.outputs.size()+plays<=1024,"AUDIO_PLAY_BUDGET");
            require(current.emitted.size()+emits<=1024 && current.emitted.size()+emits<=4096,"SIGNAL_BUDGET_EXCEEDED");
            require(current.signal_sequence<=UINT64_MAX-emits,"SIGNAL_SEQUENCE_EXHAUSTED");
            // 预留完成后才改变计数；分配失败由整个tick的事务边界处理。
            current.emitted.reserve(current.emitted.size()+emits);
            current.outputs.reserve(current.outputs.size()+plays);
            for(const auto& command:commands) {
                if(command.kind==CommandKind::signal_emit)current.emitted.push_back({++current.signal_sequence,owner.tick,command.name});
                if(command.kind==CommandKind::audio_play)current.outputs.push_back(command);
            }
            edit->commit();
            edit.reset();
        }
        void rollback_entry()noexcept override {
            edit.reset();
        }
    };
public:
    Json bundle;
    std::shared_ptr<SceneWorld> scene;
    std::optional<SpriteScene> sprite_layout;
#ifdef GG_PHYSICS_DEV
    std::unique_ptr<physics::PhysicsWorld> solver;
#endif
    std::map<std::string,Json> components;
    std::map<std::string,std::string> assets,documents;
    // 整段 WAV 首变体的音频开发组合：登记后 AUDIO_PLAY 指令才被接受。
    bool audible=false;
    // 精灵动画开发档：没有登记计划就不能开始；其它档不接受动画计划。
    bool animated_only=false;
    std::optional<AnimationPlan> animation;
    std::vector<Behavior> behaviors;
    // 调度表只在创建 World 时生成，保存 VM 的入口索引，暂停时无需重建订阅。
    std::map<std::string,std::vector<Invocation>> lifecycle,signals;
    InputRouter input;
    TouchRouter touch;
    std::optional<InputRouter> paused_physical;
    PlayerActions rpc_actions;
    std::map<std::uint64_t,PlayerActions> injected;
    std::uint64_t receive_sequence=0;
    std::vector<Signal> pending;
    std::unique_ptr<Work> work;
    RunState state=RunState::ready;
    std::uint64_t tick=0,signal_sequence=0;
    Impl(std::string world,const Json& data,const std::map<std::string,std::string>& blocks,const std::string& profile,const std::string& profile_hash):bundle(data) {
        require(bundle.dump().size()<=8388608,"BUNDLE_LIMIT_EXCEEDED");
        const auto selected=contracts::check_bundle_profile(bundle,profile,profile_hash);
        const bool mixed=selected==contracts::BundleProfile::mixed_st01;
        const bool animated=selected==contracts::BundleProfile::sprite_anim_dev;
        animated_only=animated;
        const bool sprites=selected==contracts::BundleProfile::sprite_png || animated;
        const bool physical=selected==contracts::BundleProfile::physics_dev;
        // WebAudio 开发档与 native 音频档共用音源与 AUDIO_PLAY 的准入，能力等式按各自档位补全。
        const bool webaudio=selected==contracts::BundleProfile::webaudio_dev;
        audible=selected==contracts::BundleProfile::audio_dev || webaudio;
        if(sprites)sprite_layout=bind_sprite_scene(bundle);
        const auto scene_id=text(bundle.at("scene").at("documentId"));require(bundle.at("entrySceneId")==scene_id,"BUNDLE_SCENE_MISMATCH");
        std::set<std::string> identities{scene_id};
        documents[scene_id]="scene";
        std::map<std::string,Json> block_index;
        for(const auto& block:bundle.at("blocks"))require(block_index.emplace(text(block.at("hash")),block).second,"BUNDLE_DUPLICATE_BLOCK");
        for(const auto& asset:bundle.at("assets")) {
            require(identities.insert(text(asset.at("assetId"))).second,"BUNDLE_DUPLICATE_IDENTITY");
            const auto hash=text(asset.at("blockHash")),media=text(asset.at("mediaType"));
            require(block_index.contains(hash) && block_index.at(hash).at("purpose")=="asset" &&
                block_index.at(hash).at("bytes")==asset.at("bytes"),"BUNDLE_ASSET_MISSING");
            const auto type=media.starts_with("image/")?"image":media.starts_with("audio/")?"audio":media.starts_with("font/")?"font":"binary";
            require(assets.emplace(text(asset.at("assetId")),type).second,"BUNDLE_DUPLICATE_ASSET");
        }
        std::map<std::string,std::shared_ptr<const VerifiedProgram>> programs;
        std::set<std::string> required_caps;
        for(const auto& graph:bundle.at("graphs")) {
            require(identities.insert(text(graph.at("documentId"))).second,"BUNDLE_DUPLICATE_IDENTITY");
            const auto key=text(graph.at("graphIRHash"));require(block_index.contains(key) && block_index.at(key).at("purpose")=="graph_ir" && blocks.contains(key),"BUNDLE_IR_MISSING");
            const auto& raw=blocks.at(key);require(hash(raw)==key && decimal(block_index.at(key).at("bytes"))==raw.size(),"HASH_MISMATCH");auto ir=parse(raw,1048576);
            require(ir.at("documentId")==graph.at("documentId") && ir.at("sourceVersion")==graph.at("sourceVersion"),"BUNDLE_IR_MISMATCH");
            auto execution=ir;execution.erase("sourceVersion");execution.erase("sourceMap");require(hash(execution.dump())==text(graph.at("irExecutionHash")),"HASH_MISMATCH");
            // 旧包完整性通过后先限制其可用指令版，再按各自目录核验指令。
            if(!mixed)require(ir.contains("irRevision") && ir.at("irRevision")==2,"IR_REVISION_UNSUPPORTED");
            auto verified=std::make_shared<const VerifiedProgram>(verify_ir(ir,profile));
            const bool graph2=ir.at("irRevision")==3;
            if(mixed || sprites || physical || audible) {
                require(graph.at("irRevision")==ir.at("irRevision") && graph.at("sourceSchemaVersion")==
                    (graph2?2:1),"BUNDLE_IR_MISMATCH");
                // 旧 IR 没有能力字段，统一使用逐块校验时从实际指令推导的集合。
                const auto& graph_caps=verified->required_capabilities();
                required_caps.insert(graph_caps.begin(),graph_caps.end());
            }
            std::set<std::string> node_ids;for(const auto& source:ir.at("sourceMap"))node_ids.insert(text(source.at("nodeId")));
            if(graph2)for(const auto& entry:ir.at("entries"))node_ids.insert(text(entry.at("entryId")));
            for(const auto& node:node_ids)require(identities.insert(node).second,"BUNDLE_DUPLICATE_IDENTITY");
            for(const auto& variable:ir.at("variables"))require(identities.insert(text(variable.at("id"))).second,"BUNDLE_DUPLICATE_IDENTITY");
            require(programs.emplace(key,std::move(verified)).second,"BUNDLE_DUPLICATE_GRAPH");documents[text(graph.at("documentId"))]="graph";
        }
        if(audible) {
            // 声明的能力必须等于 IR 推导的能力加音频 IO，不靠目录放宽。
            auto expected=required_caps;expected.insert("audio.io.v1");
            if(webaudio)expected.insert("host.io.1.1");
            require(bundle.at("requiredCapabilities").get<std::set<std::string>>()==expected,"BUNDLE_CAPABILITY_MISMATCH");
        }
        if(mixed) {
            // 包层能力是集合，Schema 已拒绝重复项。各 IR 块仍各自校验规范排序。
            require(bundle.at("requiredCapabilities").get<std::set<std::string>>()==required_caps,"BUNDLE_CAPABILITY_MISMATCH");
            require(!required_caps.contains("audio.source.play.v1"),"CAPABILITY_NOT_IMPLEMENTED");
        }
        for(auto map=bundle.at("inputMaps").begin();map!=bundle.at("inputMaps").end();++map){
            require(identities.insert(map.key()).second,"BUNDLE_DUPLICATE_IDENTITY");validate_input_map(map.value());documents[map.key()]="input.map";
            for(auto action=map.value().at("actions").begin();action!=map.value().at("actions").end();++action)require(identities.insert(action.key()).second,"BUNDLE_DUPLICATE_IDENTITY");
        }
        for(auto plane=bundle.at("scene").at("planes").begin();plane!=bundle.at("scene").at("planes").end();++plane)require(identities.insert(plane.key()).second,"BUNDLE_DUPLICATE_IDENTITY");
        std::vector<EntityDefinition> entities;std::uint32_t ordinal=0;std::size_t main_cameras=0;
        const auto& active_camera=bundle.at("scene").at("activeCamera");
        for(auto entry=bundle.at("scene").at("entities").begin();entry!=bundle.at("scene").at("entities").end();++entry) {
            require(identities.insert(entry.key()).second,"BUNDLE_DUPLICATE_IDENTITY");
            const auto& source=entry.value();require(source.at("scheduleOrdinal")==ordinal++,"BUNDLE_SCHEDULE_INVALID");
            const auto& transform=source.at("transform");const auto& spatial=source.at("spatial");
            const auto plane=text(spatial.at("planeId"));require(bundle.at("scene").at("planes").contains(plane),"BUNDLE_PLANE_MISSING");
            EntityDefinition entity;entity.id=entry.key();entity.author_id=entry.key();entity.author_document=scene_id;
            entity.parent_id=source.at("parentId").is_null()?"":text(source.at("parentId"));
            entity.transform={{transform.at("x"),transform.at("y")},transform.at("rotationRadians"),{transform.at("scaleX"),transform.at("scaleY")}};
            entity.plane_height=bundle.at("scene").at("planes").at(plane).at("baseHeight");entity.height_offset=spatial.at("heightOffset");
            require(std::isfinite(entity.plane_height+entity.height_offset),"RUNTIME_NON_FINITE");
            entity.vertical_min=spatial.at("vertical").at("min");entity.vertical_max=spatial.at("vertical").at("max");
            entity.visual_offset={spatial.at("visualOffset").at("x"),spatial.at("visualOffset").at("y")};
            std::string controller;std::set<std::string> singleton;
            for(auto component=source.at("components").begin();component!=source.at("components").end();++component) {
                const auto& value=component.value();require(value.at("id")==component.key() && components.emplace(component.key(),value).second,"BUNDLE_COMPONENT_ID");
                require(identities.insert(component.key()).second,"BUNDLE_DUPLICATE_IDENTITY");
                const auto type=text(value.at("type"));if(type!="graph.behavior" && type!="audio.source" && type!="physics.collider2d")require(singleton.insert(type).second,"BUNDLE_DUPLICATE_COMPONENT");
                if(type=="input.controller") {
                    require(value.at("data").at("map").at("kind")=="document" && value.at("data").at("map").at("type")=="input.map" &&
                        value.at("data").at("map").at("scopeDocumentId").is_null(),"INPUT_CONTEXT_MISSING");
                    controller=component.key();require(bundle.at("inputMaps").contains(text(value.at("data").at("map").at("id"))),"INPUT_CONTEXT_MISSING");
                }
                if((mixed || sprites || physical || audible) && type=="graph.behavior") {
                    const auto& data=value.at("data");
                    const auto graph=programs.find(text(data.at("graphIRHash")));
                    require(graph!=programs.end() && graph->second->ir().at("documentId")==data.at("graphId"),"BUNDLE_IR_MISMATCH");
                    const auto& ir=graph->second->ir();
                    const bool graph2=ir.at("irRevision")==3;
                    require(value.at("schemaVersion")==(graph2?2:1),"BUNDLE_IR_MISMATCH");
                    if(graph2 && !data.at("defaultEntryId").is_null()) {
                        const auto& entries=ir.at("entries");
                        require(std::any_of(entries.begin(),entries.end(),[&](const auto& root){
                            return root.at("entryId")==data.at("defaultEntryId");
                        }),"INVALID_ENTRY");
                    }
                }
                if(!value.at("enabled").get<bool>())continue;
                if(physical)require(type=="camera2d" || type=="input.controller" || type=="graph.behavior" ||
                    type=="physics.collider2d" || type=="physics.body2d","CAPABILITY_NOT_IMPLEMENTED");
                if(sprites)require(type=="camera2d" || type=="input.controller" || type=="graph.behavior" ||
                    type=="sprite2d","CAPABILITY_NOT_IMPLEMENTED");
                if(audible)require(type=="camera2d" || type=="input.controller" || type=="graph.behavior" ||
                    type=="audio.source","CAPABILITY_NOT_IMPLEMENTED");
                if(type=="camera2d" && !value.at("data").at("followEntity").is_null()) {
                    const auto& follow=value.at("data").at("followEntity");
                    require(follow.at("kind")=="entity" && follow.at("type")=="entity" && follow.at("scopeDocumentId")==scene_id &&
                        bundle.at("scene").at("entities").contains(text(follow.at("id"))),"CAMERA_FOLLOW_MISSING");
                }
                if(type=="sprite2d") {
                    const auto& asset=value.at("data").at("asset");
                    require(asset.at("kind")=="asset" && asset.at("type")=="image" && asset.at("scopeDocumentId").is_null() &&
                        assets.contains(text(asset.at("id"))) && assets.at(text(asset.at("id")))=="image","BUNDLE_ASSET_MISSING");
                    require(value.at("data").at("frame").is_null(),"CAPABILITY_NOT_IMPLEMENTED");
                }
                if(type=="audio.source") {
                    require(audible,"CAPABILITY_NOT_IMPLEMENTED");
                    // 首变体只接非空间声；音源与缓冲、总线的绑定由 AudioVoices 逐项核对。
                    require(value.at("data").at("spatial")==false,"AUDIO_SPATIAL_UNSUPPORTED");
                } else if(type=="physics.collider2d" && !physical)throw Error("CAPABILITY_NOT_IMPLEMENTED");
                // 没有显式 body 的碰撞体也是静态刚体，登记到同一套场景子树写守卫。
                if(type=="physics.collider2d" && entity.body==BodyMode::none)entity.body=BodyMode::static_body;
                if(type=="physics.body2d") {
                    const auto mode=text(value.at("data").at("mode"));require(physical || mode!="dynamic","CAPABILITY_NOT_IMPLEMENTED");
                    entity.body=mode=="static"?BodyMode::static_body:mode=="dynamic"?BodyMode::dynamic:BodyMode::kinematic;
                }
                if(type=="camera2d" && value.at("data").at("main").get<bool>()) {
                    ++main_cameras;require(active_camera.at("entityId")==entry.key() && active_camera.at("componentId")==component.key(),"CAMERA_MAIN_AMBIGUOUS");
                }
            }
            for(auto component=source.at("components").begin();component!=source.at("components").end();++component)
                if(component.value().at("type")=="graph.behavior" && component.value().at("enabled").get<bool>()) {
                    const auto& behavior_data=component.value().at("data");const auto ir=text(behavior_data.at("graphIRHash"));
                    require(programs.contains(ir) && programs.at(ir)->ir().at("documentId")==behavior_data.at("graphId"),"BUNDLE_IR_MISSING");
                    const auto bound=behavior_data.at("inputControllerId");
                    require(bound.is_null() || (bound.is_string() && text(bound)==controller),"INPUT_CONTEXT_MISSING");
                    Behavior behavior;behavior.entity=entry.key();behavior.component=component.key();behavior.controller=bound.is_null()?"":text(bound);
                    behavior.ordinal=source.at("scheduleOrdinal");behavior.program=programs.at(ir);
                    for(const auto& instruction:behavior.program->ir().at("code")) {
                        if(instruction.at("op")=="INPUT_VEC2")require(!behavior.controller.empty(),"INPUT_CONTEXT_MISSING");
                        if(instruction.at("op")=="AUDIO_PLAY")require(audible,"CAPABILITY_NOT_IMPLEMENTED");
                    }
                    behaviors.push_back(std::move(behavior));
                }
            entities.push_back(std::move(entity));
        }
        require(main_cameras==1,"CAMERA_MAIN_MISSING");scene=std::make_shared<SceneWorld>(std::move(world),std::move(entities));
#ifdef GG_PHYSICS_DEV
        if(physical)solver=std::make_unique<physics::PhysicsWorld>(*scene,bundle);
#endif
        std::sort(behaviors.begin(),behaviors.end(),[](const auto& a,const auto& b){return std::tie(a.ordinal,a.component)<std::tie(b.ordinal,b.component);});
        for(std::size_t i=0;i<behaviors.size();++i) {
            auto& behavior=behaviors[i];behavior.binding=std::make_shared<Binding>(*this,i);
            register_entries(i);
            const auto& data=components.at(behavior.component).at("data");behavior.vm=std::make_unique<VMInstance>(behavior.program,data.at("initialVariables"),behavior.binding);
        }
    }
    void register_entries(std::size_t index) {
        const auto& behavior=behaviors[index];
        const auto& program=*behavior.program;
        const auto& entries=program.ir().at("entries");
        std::map<std::string,std::size_t> ordered;
        for(std::size_t i=0;i<program.entries().size();++i) {
            const auto& root=entries.at(program.entries()[i].entry);
            const auto& key=program.ir().at("irRevision")==3?root.at("entryId"):root.at("event");
            ordered.emplace(text(key),i);
        }
        for(const auto& [key,i]:ordered) {
            const auto& root=entries.at(program.entries()[i].entry);
            const auto event=text(root.at("event"));
            Invocation call{index,i,{}};
            if(event=="onSignal")signals[text(root.at("signal"))].push_back(call);
            else {
                if(event=="onInput") {
                    call.action=text(root.at("action"));
                    require(behavior.binding->supports_input(call.action,"vec2"),"INPUT_CONTEXT_MISSING");
                }
                lifecycle[event].push_back(std::move(call));
            }
        }
    }
    ~Impl(){for(auto& behavior:behaviors)if(behavior.vm)behavior.vm->discard_frame();}
    void begin() {
        require(tick<UINT64_MAX,"TICK_U64_OVERFLOW");auto current=std::make_unique<Work>();
        current->previous=std::make_unique<SceneWorld>(*scene);current->signal_sequence=signal_sequence;
        current->rpc_actions=rpc_actions;
        if(injected.contains(tick))for(const auto& [player,actions]:injected.at(tick))for(const auto& [id,update]:actions) {
            if(update.family==InputFamily::delta)continue;
            const auto& value=update.value;
            const bool neutral=update.family!=InputFamily::position && ((value.is_boolean() && !value.get<bool>()) ||
                (value.is_number() && value.get<double>()==0) || (value.is_object() && value.at("x")==0 && value.at("y")==0));
            if(neutral)current->rpc_actions[player].erase(id);else current->rpc_actions[player].insert_or_assign(id,update);
        }
        for(auto& behavior:behaviors) {
            current->checkpoints.push_back(behavior.vm->checkpoint());current->budgets.push_back(10000);
            FrameContext context;context.tick=tick;context.self=scene->entity_reference(behavior.entity);
            if(!behavior.controller.empty()) {
                const auto& control=components.at(behavior.controller);const auto& info=control.at("data");const auto player=info.at("player").get<unsigned>();
                const auto& map=bundle.at("inputMaps").at(text(info.at("map").at("id")));
                auto sampled=(state==RunState::paused && paused_physical?*paused_physical:input).sample_sources(player,map);auto& values=sampled.values;
                for(auto action=map.at("actions").begin();action!=map.at("actions").end();++action) {
                    const auto family=action_family(action.value());const auto type=text(action.value().at("valueType"));const ActionUpdate* rpc=nullptr;
                    if(family==InputFamily::delta) {
                        if(injected.contains(tick) && injected.at(tick).contains(player) && injected.at(tick).at(player).contains(action.key()))rpc=&injected.at(tick).at(player).at(action.key());
                    } else if(current->rpc_actions.contains(player) && current->rpc_actions.at(player).contains(action.key()))rpc=&current->rpc_actions.at(player).at(action.key());
                    auto& value=values[action.key()];
                    if(type=="bool") {if(rpc)value=value.get<bool>() || rpc->value.get<bool>();}
                    else if(type=="f64") {
                        double scalar=value.get<double>();if(rpc)scalar=family==InputFamily::button?std::max(scalar,rpc->value.get<double>()):scalar+rpc->value.get<double>();
                        require(std::isfinite(scalar),"RUNTIME_NON_FINITE");value=family==InputFamily::delta?scalar:std::clamp(scalar,family==InputFamily::button?0.0:-1.0,1.0);
                    } else {
                        engine::Vec2 vector{value.at("x"),value.at("y")};
                        if(rpc) {
                            const engine::Vec2 extra{rpc->value.at("x"),rpc->value.at("y")};
                            if(family==InputFamily::position){if(!sampled.position_orders.contains(action.key()) || rpc->sequence>sampled.position_orders.at(action.key()))vector=extra;}
                            else vector=vector+extra;
                        }
                        require(engine::finite(vector),"RUNTIME_NON_FINITE");const auto length=engine::length(vector);
                        if(family==InputFamily::axis && length>1)vector=vector*(1/length);value={{"x",vector.x},{"y",vector.y}};
                    }
                }
                for(auto action=map.at("actions").begin();action!=map.at("actions").end();++action)if(action.value().at("valueType")=="vec2") {
                    const auto& value=values.at(action.key());context.actions[action.key()]=control.at("enabled").get<bool>()?engine::Vec2{value.at("x"),value.at("y")}:engine::Vec2{};
                }
            }
            current->contexts.push_back(std::move(context));
        }
        for(const auto& call:lifecycle["onInput"]) {
            const auto& behavior=behaviors[call.behavior];
            const auto& value=current->contexts[call.behavior].actions.at(call.action);
            const auto previous=behavior.previous_actions.contains(call.action)?behavior.previous_actions.at(call.action):engine::Vec2{};
            if(value.x!=previous.x || value.y!=previous.y)current->input_calls.push_back(call);
        }
        // 同一动作的订阅保持实体、组件和入口的顺序。
        std::stable_sort(current->input_calls.begin(),current->input_calls.end(),[](const auto& a,const auto& b){return a.action<b.action;});
        if(animation)for(const auto& player:animation->players)current->animation_heads.emplace_back(player.committed_steps,player.finished);
        scene->begin_fixed_step();work=std::move(current);
    }
    // Graph 之后、物理之前应用动画：按 player.componentId、trackIndex 排序，覆盖同 tick 的图写入。
    void apply_animation(Work& current) {
        std::vector<AnimPlayhead> heads;
        for(const auto& player:animation->players)heads.push_back(player.finished?AnimPlayhead{anim_advance(player,player.committed_steps).clip_tick,true}:anim_advance(player,player.committed_steps+1));
        SceneTransformEntry edit(*scene,current.transform_budget);
        const bool fixture=animation->source_kind=="dev_fixture";
        for(std::size_t p=0;p<animation->players.size();++p) {
            auto& player=animation->players[p];
            for(const auto& track:player.tracks) {
                const auto ref=scene->entity_reference(track.target_entity);
                const auto tick=heads[p].clip_tick;
                switch(track.field) {
                    case AnimField::local_x: {auto position=edit.local_position(ref);position.x=anim_sample_scalar(track,tick);edit.set_local_position(ref,position);break;}
                    case AnimField::local_y: {auto position=edit.local_position(ref);position.y=anim_sample_scalar(track,tick);edit.set_local_position(ref,position);break;}
                    case AnimField::local_rotation: edit.set_local_rotation_radians(ref,anim_sample_scalar(track,tick));break;
                    case AnimField::local_scale_x: {auto scale=edit.local_scale(ref);scale.x=anim_sample_scalar(track,tick);edit.set_local_scale(ref,scale);break;}
                    case AnimField::local_scale_y: {auto scale=edit.local_scale(ref);scale.y=anim_sample_scalar(track,tick);edit.set_local_scale(ref,scale);break;}
                    case AnimField::sprite_tint:
                        // 旧 fixture 保留实体级覆盖，作者计划只写明确绑定的组件。
                        edit.set_tint(ref,fixture?std::string{}:track.target_component,anim_sample_rgba(track,tick));
                        break;
                }
            }
        }
        edit.commit();
        for(std::size_t p=0;p<animation->players.size();++p)if(!animation->players[p].finished) {
            ++animation->players[p].committed_steps;animation->players[p].finished=heads[p].finished;
        }
    }
    std::optional<Invocation> next() {
        auto& current=*work;
        for(;;) {
            if(current.phase==0 || current.phase==3 || current.phase==4) {
                const auto& calls=lifecycle[current.phase==0?"onStart":current.phase==3?"onInterval":"onTick"];
                while(current.cursor<calls.size()) {
                    const auto& call=calls[current.cursor++];
                    const auto& behavior=behaviors[call.behavior];
                    if(behavior.vm->failed() || (current.phase==0 && behavior.started))continue;
                    if(current.phase==3) {
                        const auto& program=*behavior.program;
                        const auto& root=program.ir().at("entries")[program.entries()[call.entry].entry];
                        if(tick==0 || tick%root.at("intervalTicks").get<unsigned>()!=0)continue;
                    }
                    return call;
                }
                ++current.phase;current.cursor=0;continue;
            }
            if(current.phase==1) {
                while(current.cursor<current.input_calls.size()){auto call=current.input_calls[current.cursor++];if(!behaviors[call.behavior].vm->failed())return call;}
                ++current.phase;current.cursor=0;continue;
            }
            if(current.phase==2) {
                while(current.signal_cursor<pending.size()) {
                    const auto& signal=pending[current.signal_cursor];
                    const auto subscribers=signals.find(signal.name);
                    while(subscribers!=signals.end() && current.subscriber_cursor<subscribers->second.size()) {
                        const auto& call=subscribers->second[current.subscriber_cursor++];
                        if(behaviors[call.behavior].vm->failed())continue;
                        require(++current.deliveries<=4096,"SIGNAL_BUDGET_EXCEEDED");
                        return call;
                    }
                    ++current.signal_cursor;current.subscriber_cursor=0;
                }
                ++current.phase;current.cursor=0;continue;
            }
            return std::nullopt;
        }
    }
    void rollback()noexcept {
        if(!work)return;
        for(auto& behavior:behaviors)behavior.vm->discard_frame();
        scene->swap(*work->previous);
        if(animation)for(std::size_t i=0;i<animation->players.size() && i<work->animation_heads.size();++i) {
            animation->players[i].committed_steps=work->animation_heads[i].first;animation->players[i].finished=work->animation_heads[i].second;
        }
        for(std::size_t i=0;i<behaviors.size();++i)try{behaviors[i].vm->restore(std::move(work->checkpoints[i]));}catch(...){}
        work.reset();
    }
};
WorldRunner::WorldRunner(std::string id,const Json& bundle,const std::map<std::string,std::string>& blocks,const std::string& profile,const std::string& profile_hash)
    :impl_(std::make_unique<Impl>(std::move(id),bundle,blocks,profile,profile_hash)){}
WorldRunner::~WorldRunner()=default;
RunState WorldRunner::state()const{return impl_->state;}
std::uint64_t WorldRunner::next_tick()const{return impl_->tick;}
void WorldRunner::start(){require(impl_->state==RunState::ready,"RUNTIME_STATE_INVALID");require(!impl_->animated_only || impl_->animation.has_value(),"ANIMATION_PLAN_REQUIRED");impl_->state=RunState::running;}
void WorldRunner::pause(){require(impl_->state==RunState::running,"RUNTIME_STATE_INVALID");auto frozen=impl_->input;frozen.finish_tick();impl_->paused_physical=std::move(frozen);impl_->state=RunState::paused;}
void WorldRunner::resume(){require(impl_->state==RunState::paused,"RUNTIME_STATE_INVALID");impl_->paused_physical.reset();impl_->state=RunState::running;}
InputResetReceipt WorldRunner::reset_input(){
    require(!impl_->work,"RUNTIME_TICK_PENDING");auto sources=impl_->input.sources();
    if(impl_->paused_physical){auto locked=impl_->paused_physical->sources();sources.insert(locked.begin(),locked.end());}
    InputResetReceipt receipt;receipt.sources=sources.size();
    for(const auto& [player,actions]:impl_->rpc_actions)receipt.sources+=actions.size();
    for(const auto& [tick,players]:impl_->injected)for(const auto& [player,actions]:players)receipt.future_updates+=actions.size();
    impl_->touch.cancel(impl_->input);
    impl_->input.release_all();impl_->paused_physical.reset();impl_->rpc_actions.clear();impl_->injected.clear();return receipt;
}
void WorldRunner::discard_candidate_tick(){impl_->rollback();}
void WorldRunner::stop(){
    impl_->rollback();impl_->state=RunState::stopped;reset_input();
#ifdef GG_PHYSICS_DEV
    impl_->solver.reset();
#endif
    impl_->behaviors.clear();impl_->lifecycle.clear();impl_->signals.clear();impl_->components.clear();impl_->pending.clear();impl_->scene.reset();impl_->bundle=nullptr;
}
void WorldRunner::physical_input(const InputSource& source){
    require(impl_->state==RunState::running || impl_->state==RunState::paused,"RUNTIME_STATE_INVALID");
    if(impl_->state==RunState::paused && describe_control(source.device,source.control).family==InputFamily::delta)return;
    require(impl_->receive_sequence<UINT64_MAX,"INPUT_SEQUENCE_EXHAUSTED");auto value=source;value.receive_order=++impl_->receive_sequence;impl_->input.feed(value);
}
void WorldRunner::present_touch_frame(TouchFrame frame) {
    require(impl_->scene && impl_->state!=RunState::failed && impl_->state!=RunState::stopped,"RUNTIME_STATE_INVALID");
    require(frame.world==impl_->scene->id(),"TOUCH_WORLD_MISMATCH");
    for(const auto& item:frame.items) {
        if(item.kind==TouchKind::pass || item.kind==TouchKind::block || !item.enabled || !item.visible) continue;
        bool resolved=false;
        const bool button=item.kind==TouchKind::button;
        const std::string base=item.kind==TouchKind::stick?"virtual/stick":"virtual/dpad";
        for(const auto& [id,component]:impl_->components) {
            if(component.at("type")!="input.controller" || !component.at("enabled").get<bool>()) continue;
            const auto& data=component.at("data");
            if(data.at("player")!=item.player) continue;
            const auto& actions=impl_->bundle.at("inputMaps").at(text(data.at("map").at("id"))).at("actions");
            if(!actions.contains(item.action)) continue;
            const auto& action=actions.at(item.action);
            unsigned channels=0;
            for(const auto& binding:action.at("bindings")) if(binding.at("device")=="touch") {
                const auto control=text(binding.at("control"));
                if(button && control=="virtual/button/pressed") channels=3;
                if(!button && control==base+"/x") channels|=1;
                if(!button && control==base+"/y") channels|=2;
            }
            require((button ? action_family(action)==InputFamily::button : action.at("valueType")=="vec2") && channels==3,
                "TOUCH_ACTION_BINDING_INVALID");
            resolved=true;
        }
        require(resolved,"INPUT_ACTION_UNRESOLVED");
    }
    impl_->touch.present(std::move(frame),impl_->input,impl_->receive_sequence);
}
void WorldRunner::touch_pointer(const TouchPointer& event) {
    require(impl_->state==RunState::running || impl_->state==RunState::paused,"RUNTIME_STATE_INVALID");
    impl_->touch.pointer(event,impl_->input,impl_->receive_sequence);
}
void WorldRunner::touch_pointers(const std::vector<TouchPointer>& events) {
    require(impl_->state==RunState::running || impl_->state==RunState::paused,"RUNTIME_STATE_INVALID");
    impl_->touch.pointers(events,impl_->input,impl_->receive_sequence);
}
void WorldRunner::cancel_touch(std::uint64_t generation) {
    impl_->touch.cancel(generation,impl_->input);
}
std::uint64_t WorldRunner::inject(std::uint64_t at,unsigned player,const Json& actions) {
    require(impl_->state==RunState::running && player<8 && actions.is_object(),"RUNTIME_STATE_INVALID");
    require(at>=impl_->tick && at-impl_->tick<=120,"INPUT_TICK_RANGE");
    require(impl_->receive_sequence<UINT64_MAX,"INPUT_SEQUENCE_EXHAUSTED");const auto sequence=impl_->receive_sequence+1;
    auto changes=impl_->injected.contains(at) && impl_->injected.at(at).contains(player)?impl_->injected.at(at).at(player):std::map<std::string,Impl::ActionUpdate>{};
    for(auto action=actions.begin();action!=actions.end();++action) {
        require(uuid(action.key()),"INVALID_ACTION_ID");std::string type;auto family=InputFamily::axis;
        for(const auto& [id,control]:impl_->components)if(control.at("type")=="input.controller" && control.at("data").at("player")==player) {
            const auto map=text(control.at("data").at("map").at("id"));const auto& entries=impl_->bundle.at("inputMaps").at(map).at("actions");
            if(entries.contains(action.key())) {
                const auto& definition=entries.at(action.key());const auto found=text(definition.at("valueType"));
                require(type.empty() || type==found,"INPUT_ACTION_AMBIGUOUS");type=found;
                family=action_family(definition);
            }
        }
        require(!type.empty(),"INPUT_ACTION_UNRESOLVED");validate_typed_value(Json{{"type",type},{"value",action.value()}});
        if(type=="vec2" && family==InputFamily::axis)require(engine::length({action.value().at("x"),action.value().at("y")})<=1+1e-9,"INPUT_RANGE");
        if(type=="f64" && family!=InputFamily::delta)require(action.value().get<double>()>=(family==InputFamily::button?0:-1) && action.value().get<double>()<=1,"INPUT_RANGE");
        changes.insert_or_assign(action.key(),Impl::ActionUpdate{action.value(),sequence,family});
    }
    impl_->injected[at][player]=std::move(changes);
    impl_->receive_sequence=sequence;return sequence;
}
TickReceipt WorldRunner::fixed_step(const DebugControl& debug) {
    require(impl_->state==RunState::running || impl_->state==RunState::paused,"RUNTIME_STATE_INVALID");TickReceipt receipt;
    receipt.executed_tick=impl_->tick;receipt.next_tick=impl_->tick;
    try {
        if(!impl_->work)impl_->begin();auto& work=*impl_->work;
        for(;;) {
            if(!work.active)work.active=impl_->next();if(!work.active)break;
            const auto call=*work.active;auto& behavior=impl_->behaviors[call.behavior];
            require(work.world_budget>0,"WORLD_INSTRUCTION_BUDGET");InstructionBudget budget{work.budgets[call.behavior],work.world_budget};
            auto result=behavior.vm->execute(call.entry,work.contexts[call.behavior],budget,debug);
            work.budgets[call.behavior]=budget.instance;work.world_budget=budget.world;
            if(result.status==VMStatus::paused) {
                if(impl_->state==RunState::running){auto frozen=impl_->input;frozen.finish_tick();impl_->paused_physical=std::move(frozen);}
                const auto& ir=behavior.program->ir();
                receipt.paused=PausedLocation{result.pause_reason,behavior.entity,behavior.component,text(ir.at("documentId")),
                    text(ir.at("sourceMap").at(result.pc).at("nodeId")),result.pc};
                impl_->state=RunState::paused;return receipt;
            }
            if(result.status==VMStatus::failed) {
                // 矩阵预算按整个固定步共享，耗尽时恢复所有已完成入口，丢弃该步的外部输出。
                if(result.error=="TRANSFORM_WORK_BUDGET")throw Error(result.error);
                if(result.error=="RUNTIME_INSTRUCTION_LIMIT" && budget.world==0)throw Error("WORLD_INSTRUCTION_BUDGET");
                work.diagnostics.push_back({{"code",result.error},{"entityId",behavior.entity},{"componentId",behavior.component},{"pc",result.pc}});
            }
            work.active.reset();
        }
        if(impl_->animation)impl_->apply_animation(work);
#ifdef GG_PHYSICS_DEV
        if(impl_->solver){
            impl_->solver->prepare(*impl_->scene,impl_->tick);
            impl_->solver->commit_step(*impl_->scene,impl_->tick);
        }
#endif
        for(std::size_t i=0;i<impl_->behaviors.size();++i){impl_->behaviors[i].started=true;impl_->behaviors[i].previous_actions=std::move(work.contexts[i].actions);}
        impl_->pending=std::move(work.emitted);impl_->signal_sequence=work.signal_sequence;
        impl_->rpc_actions=std::move(work.rpc_actions);
        receipt.outputs=std::move(work.outputs);receipt.diagnostics=std::move(work.diagnostics);receipt.completed=true;
        impl_->input.finish_tick();impl_->injected.erase(impl_->tick);receipt.next_tick=++impl_->tick;impl_->work.reset();return receipt;
    } catch(const Error& error) {impl_->rollback();impl_->state=RunState::failed;receipt.diagnostics.push_back({{"code",error.code},{"scope","world"}});return receipt;}
    catch(...){impl_->rollback();impl_->state=RunState::failed;throw;}
}
const SceneWorld& WorldRunner::published_scene()const {require(impl_->scene!=nullptr,"RUNTIME_STOPPED");return impl_->work?*impl_->work->previous:*impl_->scene;}
Json WorldRunner::physics_body(const std::string& entity)const{
#ifdef GG_PHYSICS_DEV
    if(impl_->solver)return impl_->solver->read_body(entity);
#endif
    throw Error("PHYSICS_PROFILE_UNSUPPORTED");
}
Json WorldRunner::physics_events(std::uint64_t deliver_at_tick)const{
#ifdef GG_PHYSICS_DEV
    if(impl_->solver){
        Json events=Json::array();
        for(const auto& e:impl_->solver->contacts().events_for_tick(deliver_at_tick))events.push_back(physics::contact_event_json(e));
        return events;
    }
#endif
    throw Error("PHYSICS_PROFILE_UNSUPPORTED");
}
void WorldRunner::attach_animation(AnimationPlan plan) {
    require(impl_->state==RunState::ready && !impl_->work,"RUNTIME_STATE_INVALID");
    require(impl_->animated_only,"ANIMATION_PROFILE_REQUIRED");
    const auto issues=validate_animation_plan(plan);
    if(!issues.empty())throw Error(issues.front().code);
    require(plan.track_registry_hash==contracts::animation_track_registry_hash(),"ANIMATION_TRACK_REGISTRY_MISMATCH");
    // 目标绑定：实体存在、所属精灵组件为同一实体上启用的 sprite2d@2、缩放键的符号与初始轴一致。
    std::set<std::string> owners;
    for(auto& player:plan.players) {
        require(owners.insert(player.owner_entity).second,"ANIMATION_PLAYER_DUPLICATE");
        require(impl_->scene->entities().contains(player.owner_entity),"ANIMATION_TRACK_TARGET");
        const auto& entity=impl_->bundle.at("scene").at("entities").at(player.owner_entity);
        const auto& initial=impl_->scene->entity(player.owner_entity).definition.transform.scale;
        std::set<std::string> channels;
        for(const auto& track:player.tracks) {
            const auto channel=std::string(anim_field_id(track.field))+"/"+track.target_component;
            require(channels.insert(channel).second,"ANIMATION_TRACK_DUPLICATE");
            if(anim_field_is_tint(track.field)) {
                const auto component=entity.at("components").find(track.target_component);
                require(component!=entity.at("components").end() && component->at("type")=="sprite2d" &&
                    component->at("schemaVersion")==2 && component->at("enabled")==true,"ANIMATION_TRACK_TARGET");
            } else if(anim_field_is_scale(track.field)) {
                const double sign=track.field==AnimField::local_scale_x?initial.x:initial.y;
                for(const auto& key:track.keys)require((key.value<0)==(sign<0),"ANIMATION_SCALE_SIGN");
            }
        }
    }
    std::sort(plan.players.begin(),plan.players.end(),[](const auto& a,const auto& b){return a.component_id<b.component_id;});
    for(auto& player:plan.players) {player.committed_steps=0;player.finished=false;}
    impl_->animation=std::move(plan);
}
Json WorldRunner::animation_state()const {
    Json state=Json::array();
    if(!impl_->animation)return state;
    for(const auto& player:impl_->animation->players) {
        const auto head=anim_advance(player,player.committed_steps);
        state.push_back({{"componentId",player.component_id},{"committedSteps",player.committed_steps},
            {"finished",player.finished},{"clipTick",player.finished?std::min(player.committed_steps,player.duration_ticks):head.clip_tick}});
    }
    return state;
}
SpriteFrame WorldRunner::sprite_frame(double alpha,std::uint64_t frame_id,std::uint64_t generation)const {
    require(impl_->sprite_layout.has_value(),"RENDER_PROFILE_UNSUPPORTED");
    return render_sprite_frame(*impl_->sprite_layout,published_scene(),alpha,impl_->tick,frame_id,generation);
}
Json WorldRunner::variables(const std::string& entity,const std::string& component)const {
    for(const auto& behavior:impl_->behaviors)if(behavior.entity==entity && behavior.component==component)return behavior.vm->variables();
    throw Error("RUNTIME_COMPONENT_MISSING");
}
}
