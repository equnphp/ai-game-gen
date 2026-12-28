// 摘要使用既有text校验后比较，不依赖JSON到std::string的隐式转换。
// 只有COMMIT成功后返回持久化收据；历史通过版本指针切换保留旧正文。
#include "core/application/session.hpp"
#include "core/document/motion_model.hpp"
#include "core/document/motion_registry.hpp"
#include "core/document/map_model.hpp"
#include "core/document/model_v2.hpp"
#include "core/document/scene3d_model.hpp"
#include "core/storage/sqlite/repository.hpp"
#include "core/assets/logical_path.hpp"
#include "contracts.hpp"
#include <algorithm>
#include <limits>
#include <set>
namespace gg {
namespace {
std::string host_platform() {
#if defined(_WIN32) && defined(__aarch64__)
    return "windows-arm64";
#elif defined(_WIN32) && defined(__x86_64__)
    return "windows-x64";
#elif defined(__ANDROID__) && defined(__aarch64__)
    return "android-arm64-v8a";
#elif defined(__APPLE__) && defined(__aarch64__)
    return "macos-arm64";
#elif defined(__APPLE__) && defined(__x86_64__)
    return "macos-x86_64";
#elif defined(__linux__) && defined(__aarch64__)
    return "linux-arm64";
#elif defined(__linux__) && defined(__x86_64__)
    return "linux-x64";
#else
    return "unknown";
#endif
}
bool scene3d_creation_host() {
#if defined(_WIN64) && !defined(_M_ARM64EC) && !defined(__arm64ec__)
    return host_platform() == "windows-x64";
#elif defined(__ANDROID__) && defined(__aarch64__)
    // 安卓只在场景注册可用时开放创作。运行物理与导出仍各自检查能力。
    return host_platform() == "android-arm64-v8a";
#else
    return false;
#endif
}
Json creation_capabilities(const std::string& schema_hash) {
    const bool available = scene3d_creation_host() && scene3d_model::available();
    Json reasons = Json::array();
    if (!scene3d_creation_host()) reasons.push_back("SCENE3D_PLATFORM_UNSUPPORTED");
    if (!scene3d_model::available()) reasons.push_back("UNSUPPORTED_SCHEMA");
    const auto& registry = scene3d_model::bound_registry_hash();
    return {{"hostPlatform", host_platform()},
            {"schemaCatalogHash", schema_hash},
            {"modes", {
                {"2d", {{"available", true}, {"reasonCodes", Json::array()}}},
                {"2.5d", {{"available", true}, {"reasonCodes", Json::array()}}},
                {"3d", {{"available", available}, {"reasonCodes", reasons},
                        {"registryHash", registry ? Json(*registry) : Json(nullptr)},
                        {"schemaVersion", available ? Json(1) : Json(nullptr)}}}}}};
}
const Json* json_at_path(Json& value, const std::vector<std::string>& parts) {
    Json* current = &value;
    for (const auto& part : parts) {
        if (current->is_array()) {
            const auto index = std::stoull(part);
            if (index >= current->size()) return nullptr;
            current = &current->at(index);
        } else {
            const auto found = current->find(part);
            if (found == current->end()) return nullptr;
            current = &found.value();
        }
    }
    return current;
}

Json authoring_diff(const State& before, const State& after, const Json& changes) {
    Json result = Json::array();
    for (const Json& change : changes) {
        const auto document_id = text(change.at("documentId"));
        const auto field_path = text(change.at("fieldPath"));
        const auto& before_document = before.documents.at(document_id);
        const auto& after_document = after.documents.at(document_id);
        const auto resolve_path = [](const Document& document, const Json& change, const std::string& field_path) {
            std::string path;
            if (change.contains("objectId") && !change.at("objectId").is_null()) {
                const auto object_id = text(change.at("objectId"));
                bool object_found = false;
                for (std::size_t index = 0; index < document.body.at("objects").size(); ++index) {
                    if (document.body.at("objects").at(index).at("id") == object_id) {
                        path = "/objects/" + std::to_string(index) + "/" + field_path;
                        object_found = true;
                        break;
                    }
                }
                if (!object_found) throw Error("INVALID_REFERENCE");
            } else path = "/" + field_path;
            return path;
        };
        const auto before_path = resolve_path(before_document, change, field_path);
        const auto after_path = resolve_path(after_document, change, field_path);
        const auto before_parts = scene3d_model::field_path(before_document, before_path, false);
        const auto after_parts = scene3d_model::field_path(after_document, after_path, false);
        const Json* before_value = json_at_path(const_cast<Document&>(before_document).body, before_parts);
        const Json* after_value = json_at_path(const_cast<Document&>(after_document).body, after_parts);
        Json item = {{"documentId", document_id}, {"objectId", change.value("objectId", Json(nullptr))},
                     {"fieldPath", field_path}, {"before", before_value ? *before_value : Json(nullptr)},
                     {"after", after_value ? *after_value : Json(nullptr)}};
        if (change.contains("unit")) item["unit"] = change.at("unit");
        result.push_back(std::move(item));
    }
    return result;
}
Json authoring_conflicts(const Json& request, const State& state, const std::string& current_revision, const char* reason) {
    Json result = Json::array();
    for (const Json& change : request.at("params").at("changes")) {
        const auto document_id = text(change.at("documentId"));
        const auto field_path = text(change.at("fieldPath"));
        const auto object_id = change.value("objectId", Json(nullptr));
        Json current_value = nullptr;
        const auto document = state.documents.find(document_id);
        if (document != state.documents.end()) {
            std::string path;
            if (!object_id.is_null()) {
                for (std::size_t index = 0; index < document->second.body.at("objects").size(); ++index) {
                    if (document->second.body.at("objects").at(index).at("id") == object_id) {
                        path = "/objects/" + std::to_string(index) + "/" + field_path;
                        break;
                    }
                }
            } else path = "/" + field_path;
            if (!path.empty()) {
                const auto registered_unit = scene3d_model::field_unit(document->second, path);
                if (change.contains("unit") && (!registered_unit.has_value() || text(change.at("unit")) != *registered_unit))
                    throw Error("UNIT_MISMATCH");
                const auto parts = scene3d_model::field_path(document->second, path, false);
                const Json* value = json_at_path(const_cast<Document&>(document->second).body, parts);
                if (value) current_value = *value;
            }
        }
        result.push_back({{"documentId", document_id}, {"objectId", object_id}, {"fieldPath", field_path},
                          {"expectedValue", change.at("expectedValue")}, {"currentValue", current_value},
                          {"baseRevision", text(request.at("expectedRevision"))}, {"currentRevision", current_revision},
                          {"reason", reason}});
    }
    return result;
}
}
const std::string& Session::author_registry_hash() const {
    // 活动发现和提案共用本机构建身份；3D工程使用其独立作者注册。
    if(format_==2 && is_open()) {
        const auto state=const_cast<Session*>(this)->load_state();
        const auto generation=minimum_registry(state);
        if(generation==ModelRegistry::scene3d || generation==ModelRegistry::fps_rules || generation==ModelRegistry::fps_rules_v2 || generation==ModelRegistry::motion)
            return registry_hash(generation);
    }
    return registry_hash(format_==2?active_author_registry():ModelRegistry::legacy);
}
std::int64_t Session::head() { return store_.scalar("SELECT head_revision FROM project WHERE singleton=1").get<std::int64_t>(); }
void Session::writable() {
    require(read_only_.empty(), "READ_ONLY"); require(!recovery_required_, "IO_ERROR");
    location_->verify(); require(location_->available() >= 4194304, "STORAGE_FULL");
}
void Session::expected(const Json& r) {
    require(decimal(r.at("expectedRevision")) == static_cast<std::uint64_t>(head()),
        r.at("protocolVersion")=="1.1"?"VERSION_MISMATCH":"REVISION_CONFLICT");
}
void Session::expire_proposals() {
    const auto now = std::chrono::steady_clock::now();
    for (auto i = proposals_.begin(); i != proposals_.end();) {
        if (i->second.expires <= now) i = proposals_.erase(i); else ++i;
    }
    for(auto& [id,cached]:volatile_requests_)if(!cached.proposal.empty() && !proposals_.contains(cached.proposal))cached.result.clear();
}
Document Session::load_version(const std::string& id,const std::string& version) {
    return read_document_version(store_,id,version);
}
State Session::load_state(const std::optional<std::string>& snapshot) {
    std::optional<Transaction> view;
    if(snapshot && sqlite3_get_autocommit(store_.handle()))view.emplace(store_,Transaction::Access::read);
    try {return read_repository_state(store_,format_,project_,branch_,snapshot);}
    catch(const Error& error) {
        if(error.code=="SNAPSHOT_CATALOG_UNSUPPORTED")throw Error("UNSUPPORTED_SCHEMA");
        throw;
    }
}
void Session::open_metadata() {
    const auto rows = store_.query("SELECT project_id,branch_id,settings_document_id,initialized,format_version FROM project WHERE singleton=1");
    require(rows.size() == 1 && rows[0][3] == 1 && (rows[0][4] == 1 || rows[0][4] == 2), "DATABASE_CORRUPT");
    format_ = rows[0][4].get<int>();
    project_ = text(rows[0][0]); branch_ = text(rows[0][1]); settings_ = text(rows[0][2]);
    require(uuid(project_) && uuid(branch_) && uuid(settings_), "DATABASE_CORRUPT");
    auto state = load_state();
    bool known = true;
    for (const auto& [id,d] : state.documents) {
        if (!known_document(d)) known = false;
        else if (registered_model(d)) {
            // 未安装的组件/节点或未来闭合字段只读保留，不能通过打开工程抹掉原文。
            try {validate_model(d,d.kind=="motion.space"?ModelRegistry::motion:
                                  d.kind=="scene3d.fps_rules"?(d.schema==2?ModelRegistry::fps_rules_v2:ModelRegistry::fps_rules):
                scene3d_model::supports(d)?ModelRegistry::scene3d:active_author_registry());}catch(const Error&){known=false;}
        }
    }
    if (known) validate_state(state,settings_);
    // 历史包含未知登记时，即使当前 head 只剩空场景也须保留原库。
    if(format_==2)
        for(const auto& row:store_.query("SELECT schema_catalog_hash FROM snapshots WHERE manifest_format=2 UNION SELECT json_extract(forward_json,'$.schemaCatalogHash') FROM transactions WHERE json_type(forward_json,'$.schemaCatalogHash') IS NOT NULL UNION SELECT json_extract(inverse_json,'$.schemaCatalogHash') FROM transactions WHERE json_type(inverse_json,'$.schemaCatalogHash') IS NOT NULL")) {
            if(!row[0].is_string() || !registry_from_hash(text(row[0]))) {
                known=false;
                break;
            }
        }
    if(!known)read_only_.push_back("UNSUPPORTED_SCHEMA");
}
void Session::insert_version(const Document& d, std::int64_t revision) {
    store_.run("INSERT INTO document_versions VALUES(?,?,?,?,?,?,?)",
        {d.version,d.id,d.kind,d.schema,d.body.dump(),d.content_hash,revision});
    for (const auto& ref : references(d)) {
        if (format_ == 1) store_.run("INSERT INTO document_refs VALUES(?,?,?,?,1)", {d.version,ref.path,ref.kind,ref.target});
        else {
            const auto type = ref.expected_type.empty() ? (ref.kind == "document" ? "scene" : ref.kind == "asset" ? "image" : "entity") : ref.expected_type;
            const Json scope = ref.kind == "entity" || ref.kind == "subobject" ? Json(ref.scope_document.empty()?d.id:ref.scope_document) : Json(nullptr);
            store_.run("INSERT INTO document_refs VALUES(?,?,?,?,?,?,?)", {d.version,ref.path,ref.kind,ref.target,type,scope,ref.required});
        }
    }
}
void Session::record_identities(const State& before, const State& after, std::int64_t revision, bool restoring, bool dry_run) {
    auto identity = [&](const std::string& id, const std::string& kind, const std::string& scope,
                        const std::string& type, bool existed) {
        const auto rows = store_.query("SELECT identity_kind,scope_id,type_name FROM identities WHERE stable_id=?", {id});
        if (rows.empty()) {
            require(!restoring || existed, "INVALID_REFERENCE");
            if (!dry_run) store_.run("INSERT INTO identities VALUES(?,?,?,?,?)", {id,kind,scope,type,revision});
        } else {
            require(rows[0] == Row{kind,scope,type} && (existed || restoring), "INVALID_REFERENCE");
        }
    };
    for (const auto& [id,d] : after.documents) {
        identity(id,"document",project_,d.kind,before.documents.contains(id));
        if (d.kind == "scene") for (auto e = d.body.at("entities").begin(); e != d.body.at("entities").end(); ++e) {
            const bool existed = before.documents.contains(id) && before.documents.at(id).body.at("entities").contains(e.key());
            identity(e.key(),"entity",id,"entity",existed);
        }
        if (registered_model(d)) {
            std::set<std::string> prior;
            if (before.documents.contains(id) && registered_model(before.documents.at(id)))
                for (const auto& object : model_identities(before.documents.at(id))) prior.insert(object.id);
            for (const auto& object : model_identities(d)) {
                if (object.kind != "entity" || d.kind != "scene")
                    identity(object.id,object.kind,object.scope,object.type,prior.contains(object.id));
            }
        }
    }
    for (const auto& id : after.assets) identity(id,"asset",project_,"asset",before.assets.contains(id));
}
std::string Session::snapshot(const State& state, std::int64_t revision, const std::string& reason) {
    // 按整份候选选择一次写入登记，并以该版规则复核，清单和行随后共用同一个摘要。
    const auto registry=minimum_registry(state);
    if(state.format==2)validate_state(state,settings_,registry);
    const auto id=random_uuid();auto m=manifest(state,project_,branch_,revision,registry);
    if (state.format == 1) for (const auto& asset : state.assets) m["assets"].push_back({{"id",asset},{"hash",asset_metadata(asset).at("hash")}});
    if (format_ == 1) store_.run("INSERT INTO snapshots VALUES(?,?,?,?,0,?)", {id,revision,reason,hash(m.dump()),now_ms()});
    else {
        const auto original=m.dump();
        store_.run("INSERT INTO snapshots VALUES(?,?,?,?,2,?,?,0,?)", {id,revision,reason,hash(original),m.at("schemaCatalogHash"),original,now_ms()});
    }
    for (const auto& [doc,d] : state.documents)
        store_.run("INSERT INTO snapshot_documents VALUES(?,?,?)", {id,doc,d.version});
    for (const auto& asset : state.assets) {
        if (format_ == 1) store_.run("INSERT INTO snapshot_assets VALUES(?,?)", {id,asset});
        else store_.run("INSERT INTO snapshot_assets VALUES(?,?,?)", {id,asset,state.asset_versions.at(asset).version});
    }
    prune_snapshots(id);
    return id;
}
void Session::prune_snapshots(const std::string& keep) {
    if(format_==1) {
        store_.run("DELETE FROM snapshots WHERE snapshot_id<>? AND locked=0 AND snapshot_id NOT IN "
            "(SELECT snapshot_id FROM snapshots WHERE locked=0 ORDER BY revision DESC LIMIT 20)",{keep});
        return;
    }
    // 自动轮替和显式 GC 共用历史读者；整批在调用方写事务中，校核失败时连同 pin 或新快照回滚。
    const auto victims=store_.query("SELECT snapshot_id FROM snapshots WHERE snapshot_id<>? AND locked=0 "
        "AND snapshot_id NOT IN (SELECT snapshot_id FROM snapshot_consumers) AND snapshot_id NOT IN "
        "(SELECT snapshot_id FROM snapshots WHERE locked=0 ORDER BY revision DESC,rowid DESC LIMIT 20)",{keep});
    for(const auto& row:victims) {
        (void)load_state(text(row[0]));
        store_.run("DELETE FROM snapshots WHERE snapshot_id=?",{row[0]});
    }
}
void Session::save_request(const Json& r, const std::string& digest, const std::string& result, const Json& revision) {
    store_.run("INSERT INTO requests VALUES(?,?,?,?,?,?)", {r.at("requestId"),r.at("op"),digest,result,revision,now_ms()});
}
std::string Session::commit(const Json& r, const std::string& digest, State next, const std::string& kind,
                            const Control& control, const std::string& source,
                            const std::function<void(std::int64_t)>& extra, const std::function<void()>& before_persist,
                            const std::function<void()>& final_check) {
    writable(); expected(r);
    auto previous = load_state();
    const auto before_registry=minimum_registry(previous),after_registry=minimum_registry(next);
    validate_state(next,settings_,after_registry);
    const auto old_head = head(); require(old_head < INT64_MAX, "LIMIT_EXCEEDED"); const auto revision = old_head + 1;
    const auto txid = random_uuid();
    for (auto& [id,d] : next.documents) {
        if (d.version.empty() || (previous.documents.contains(id) && d.version == previous.documents.at(id).version && d.body != previous.documents.at(id).body)) {
            d.version = random_uuid(); d.content_hash = hash(d.body.dump());
        }
    }
    auto forward = delta(previous,next), inverse = delta(next,previous);
    if(includes_maps(before_registry) || includes_maps(after_registry)) {
        // 只有涉及 C 的新历史扩展该字段；旧 A/B 的事务数据继续按旧格式读取。
        forward["schemaCatalogHash"]=registry_hash(after_registry);
        inverse["schemaCatalogHash"]=registry_hash(before_registry);
    }
    control.checkpoint(); control.commit_gate();
    Transaction tx(store_);
    require(head() == old_head, "REVISION_CONFLICT");
    if (before_persist) before_persist();
    store_.run("INSERT INTO transactions VALUES(?,?,?,?,?,?,?,?,?)",
        {revision,txid,old_head,r.at("requestId"),kind,source.empty()?Json(nullptr):Json(source),
         forward.dump(),inverse.dump(),now_ms()});
    record_identities(previous,next,revision,kind=="restore" || kind=="undo" || kind=="redo");
    if (extra) extra(revision);
    if (format_ == 2) for (const auto& [id,asset] : next.asset_versions) {
        if (store_.query("SELECT asset_id FROM assets WHERE asset_id=?", {id}).empty()) store_.run("INSERT INTO assets VALUES(?,?,?,?,?,1,?)",
            {id,asset.content_hash,asset.media_type,asset.source.dump(),asset.license.dump(),revision});
        if (store_.query("SELECT asset_version_id FROM asset_versions WHERE asset_version_id=?", {asset.version}).empty())
            store_.run("INSERT INTO asset_versions VALUES(?,?,?,?,?,?,?,?)", {asset.version,id,asset.content_hash,asset.media_type,
                asset.metadata.dump(),asset.source.dump(),asset.license.dump(),revision});
    }
    for (const auto& [id,d] : next.documents) {
        if (store_.query("SELECT version_id FROM document_versions WHERE version_id=?", {d.version}).empty())
            insert_version(d,revision);
    }
    store_.run("DELETE FROM document_heads");
    for (const auto& [id,d] : next.documents) store_.run("INSERT INTO document_heads VALUES(?,?)", {id,d.version});
    store_.run("DELETE FROM asset_heads");
    for (const auto& id : next.assets) {
        if (format_ == 1) store_.run("INSERT INTO asset_heads VALUES(?)", {id});
        else store_.run("INSERT INTO asset_heads VALUES(?,?)", {id,next.asset_versions.at(id).version});
    }
    const auto& settings = next.documents.at(settings_).body;
    store_.run("UPDATE project SET name=?,default_scene_id=?,head_revision=? WHERE singleton=1",
               {settings.at("name"),settings.at("defaultSceneId"),revision});
    if (kind=="undo" || kind=="redo")
        store_.run("UPDATE history_entries SET applied=? WHERE transaction_id=?", {kind=="redo",source});
    else {
        store_.run("DELETE FROM history_entries WHERE applied=0");
        store_.run("INSERT INTO history_entries VALUES((SELECT COALESCE(MAX(slot),0)+1 FROM history_entries),?,1)", {txid});
        store_.run("DELETE FROM history_entries WHERE slot NOT IN (SELECT slot FROM history_entries ORDER BY slot DESC LIMIT 200)");
    }
    const auto snap = snapshot(next,revision,kind);
    Json data = {{"transactionId",txid},{"revision",std::to_string(revision)},{"snapshotId",snap},{"durable",true}};
    if (kind=="undo") data["undoneTransactionId"]=source;
    if (kind=="redo") data["redoneTransactionId"]=source;
    if (r.at("op")=="project.upgrade.commit") {
        const auto migration=store_.query("SELECT migration_id,source_backup_hash FROM format_migrations WHERE from_version=1 AND to_version=2");
        require(migration.size()==1,"MIGRATION_BLOCKED");
        data.update(Json{{"projectId",project_},{"headRevision",std::to_string(revision)},{"formatVersion",2},
            {"backupHash",migration[0][1]},{"migrationId",migration[0][0]}});
    }
    if (kind=="attach") {
        const auto upload = r.at("params").at("uploadId");
        data["assetId"] = store_.scalar("SELECT asset_id FROM uploads WHERE upload_id=?", {upload});
        const auto metadata = asset_metadata(text(data["assetId"]));
        data["contentHash"] = metadata.at("hash");
        if (metadata.at("metadata").at("assetType") == "model") {
            data["assetVersion"] = metadata;
            data["glb"] = metadata.at("metadata").at("model");
        }
    }
    // 收据先编码并与数据同事务保存，COMMIT后不再为业务结果分配大对象。
    auto result = envelope(r,data); save_request(r,digest,result,revision);
    Json event = {{"type","project.committed"},{"revision",std::to_string(revision)},{"transactionId",txid},
                  {"requestId",r.at("requestId")},{"changedDocumentIds",Json::array()}};
    for (auto i=forward.at("documentHeads").begin();i!=forward.at("documentHeads").end();++i)
        event["changedDocumentIds"].push_back(i.key());
    if (final_check) final_check();
    tx.commit();
    try { control.publish(event); } catch (...) { /* 事件丢失由gap和request.lookup恢复，不能逆转已提交结果。 */ }
    return result;
}
std::string Session::create(const Json& r, const std::string& digest, const Control& control) {
    require(!is_open(), "PROJECT_BUSY"); const auto& p = r.at("params");
    const auto mode = p.value("authoringMode", "2d");
    require(mode == "2d" || mode == "2.5d" || mode == "3d", "TYPE_MISMATCH");
    const bool is3d = mode == "3d";
    if (is3d) {
        require(scene3d_model::available(), "UNSUPPORTED_SCHEMA");
        require(scene3d_creation_host(), "SCENE3D_PLATFORM_UNSUPPORTED");
        require(r.at("protocolVersion") == "1.1", "FORMAT_UPGRADE_REQUIRED");
    }
    bool fresh = true;
    try { location_ = root_.project(text(p.at("directory")),true,true); }
    catch (const Error& e) {
        if (e.code != "ALREADY_EXISTS") throw;
        fresh = false; location_ = root_.project(text(p.at("directory")),false,true);
    }
    try {
        store_.open(location_->database,fresh,false);
        if (!fresh) {
            open_metadata();
            const auto rows = store_.query("SELECT request_hash,result_json,op FROM requests WHERE request_id=?", {r.at("requestId")});
            require(rows.size()==1 && rows[0][0]==digest && rows[0][2]=="project.create", "ALREADY_EXISTS");
            return text(rows[0][1]);
        }
        project_=text(p.at("projectId")); branch_=random_uuid(); settings_=text(p.at("settingsId"));
        format_ = r.at("protocolVersion") == "1.1" ? 2 : 1;
        const auto scene = text(p.at("defaultSceneId"));
        State state;
        state.documents.emplace(settings_,Document{settings_,random_uuid(),"project.settings","",1,
            {{"name",p.at("name")},{"defaultSceneId",scene},{"extensions",Json::object()}}});
        if (is3d) state.documents.emplace(scene,Document{scene,random_uuid(),"scene3d","",1,
            scene3d_model::empty_scene(p.at("name").get<std::string>())});
        else state.documents.emplace(scene,Document{scene,random_uuid(),"scene","",1,
            {{"name","Scene"},{"entities",Json::object()},{"extensions",Json::object()}}});
        if (format_ == 2) {
            state.format = 2;
            auto& settings = state.documents.at(settings_);
            settings.schema = 2;
            settings.body.update(Json{{"unitsPerMeter",100},{"fixedStepHz",60},{"enabledModules",{"scene","render","input"}},
                {"entryGraphs",Json::array()}});
            if (is3d) settings.body["enabledModules"] = {"scene3d","render","input"};
            auto& initial_scene = state.documents.at(scene);
            if (!is3d) {
                initial_scene.schema = 2;
                initial_scene.body["planes"] = {{random_uuid(),{{"name","Default"},{"baseHeight",0}}}};
            }
        }
        validate_state(state,settings_); control.checkpoint(); control.commit_gate();
        Transaction tx(store_); store_.exec(format_ == 2 ? ddl_v2 : ddl);
        const auto txid=random_uuid();
        store_.run("INSERT INTO transactions VALUES(0,?,NULL,?,'init',NULL,?,?,?)",
                   {txid,r.at("requestId"),Json::object().dump(),Json::object().dump(),now_ms()});
        store_.run("INSERT INTO project VALUES(1,?,?,?,?,?,?,0,'gg-json-v1',1)",
                   {project_,branch_,format_,p.at("name"),settings_,scene});
        record_identities(State{},state,0,false);
        for (auto& [id,d] : state.documents) {
            d.content_hash=hash(d.body.dump()); insert_version(d,0);
            store_.run("INSERT INTO document_heads VALUES(?,?)", {id,d.version});
        }
        snapshot(state,0,"init");
        Json data={{"projectId",project_},{"branchId",branch_},{"headRevision","0"},
                   {"settingsId",settings_},{"defaultSceneId",scene},{"formatVersion",format_},
                   {"authoringMode",mode},{"entrySceneId",scene}};
        if (is3d) {
            data["scene3dSchemaHash"] = scene3d_model::schema_hash();
            data["creationReceiptVersion"] = "scene3d-create/1";
            data["schemaCatalogHash"] = scene3d_model::bound_registry_hash().value();
        }
        auto result=envelope(r,data);
        save_request(r,digest,result,0); tx.commit(); return result;
    } catch (...) { store_.close(); location_.reset(); project_.clear(); format_=1; throw; }
}
Json Session::query(const Json& r, const Control&) {
    const auto op=text(r.at("op")); const auto& p=r.at("params");
    if (op=="project.create.capabilities") return creation_capabilities(registry_hash(ModelRegistry::public_offline));
    if (op=="project.read") {
        Json data={{"id",project_},{"name",store_.scalar("SELECT name FROM project")},{"formatVersion",format_},
                {"headRevision",std::to_string(head())},{"rootDocuments",{{"settingsId",settings_},
                 {"defaultSceneId",store_.scalar("SELECT default_scene_id FROM project")}}},{"readOnlyReasons",read_only_},
                {"schemaCatalogHash",author_registry_hash()}};
        // 2D 与 2.5D 共用 scene@2，重开时只能依据本工程创建回执区分，不能靠对象数量或名字推断。
        const auto created=store_.query("SELECT result_json FROM requests WHERE op='project.create' LIMIT 2",{});
        if (created.size()==1) {
            const auto receipt=parse(text(created[0][0]));
            if (receipt.contains("data") && receipt["data"].is_object()) {
                const auto& info=receipt["data"];
                if (info.value("projectId","")==project_ && info.value("authoringMode","")=="2.5d")
                    data["authoringMode"]="2.5d";
            }
        }
        return data;
    }
    if (op=="document.list") {
        Json docs=Json::array(); const auto rows=store_.query(
            "SELECT h.document_id,d.kind,d.schema_version,d.version_id,d.content_hash FROM document_heads h "
            "JOIN document_versions d ON d.version_id=h.version_id WHERE h.document_id>? ORDER BY h.document_id LIMIT ?",
            {p.value("afterId",""),p.at("limit").get<int>()+1});
        for (std::size_t i=0;i<std::min(rows.size(),p.at("limit").get<std::size_t>());++i) {
            const auto& x=rows[i]; docs.push_back({{"id",x[0]},{"kind",x[1]},{"schemaVersion",x[2]},{"versionId",x[3]},{"contentHash",x[4]}});
        }
        return {{"documents",docs},{"nextAfterId",rows.size()>docs.size()?docs.back().at("id"):Json(nullptr)}};
    }
    if (op=="document.read") {
        const auto id=text(p.at("documentId"));
        Document d;std::int64_t revision;
        if (p.contains("snapshotId")) {
            // 正文和修订一起来自校验过的同一快照视图，避免再从另一视图读一次版本。
            Transaction view(store_,Transaction::Access::read);
            auto state=load_state(text(p.at("snapshotId"))); require(state.documents.contains(id),"NOT_FOUND");
            d=std::move(state.documents.at(id));
            revision=store_.scalar("SELECT revision FROM snapshots WHERE snapshot_id=?", {p.at("snapshotId")}).get<std::int64_t>();
        } else {
            revision=head();
            d=load_version(id,text(store_.scalar("SELECT version_id FROM document_heads WHERE document_id=?", {id})));
        }
        // 未绑定 C 的构建可枚举只读工程中的文档，但不能把 C 正文作为已支持模型返回。
        if(d.kind=="motion.space")require(motion_model::supports(d) && motion_registry::bound_hash(),"UNSUPPORTED_SCHEMA");
        if(map_model::supports(d))require(includes_maps(active_author_registry()),"UNSUPPORTED_SCHEMA");
        if(scene3d_model::supports(d))require(scene3d_model::available(),"UNSUPPORTED_SCHEMA");
        const auto author_registry=active_author_registry();
        if(export_config(d))require(author_registry==ModelRegistry::public_offline || includes_animation(author_registry),"UNSUPPORTED_SCHEMA");
        return {{"documentId",id},{"body",d.body},{"kind",d.kind},{"schemaVersion",d.schema},
                {"versionId",d.version},{"contentHash",d.content_hash},{"revision",std::to_string(revision)}};
    }
    if (op=="history.read") {
        Json entries=Json::array();
        for (const auto& row:store_.query("SELECT revision,transaction_id,kind,source_transaction_id FROM transactions "
              "WHERE revision<? ORDER BY revision DESC LIMIT ?", {p.contains("beforeRevision")?Json(decimal(p.at("beforeRevision"))):Json(INT64_MAX),p.at("limit")}))
            entries.push_back({{"revision",std::to_string(row[0].get<std::int64_t>())},{"transactionId",row[1]},
                               {"kind",row[2]},{"sourceTransactionId",row[3]}});
        return {{"transactions",entries},{"undoCount",store_.scalar("SELECT COUNT(*) FROM history_entries WHERE applied=1")},
                {"redoCount",store_.scalar("SELECT COUNT(*) FROM history_entries WHERE applied=0")}};
    }
    if (op=="snapshot.list") {
        Json entries=Json::array(); const auto rows=store_.query("SELECT snapshot_id,revision,reason,locked,manifest_hash "
            "FROM snapshots WHERE snapshot_id>? ORDER BY snapshot_id LIMIT ?", {p.value("afterId",""),p.at("limit").get<int>()+1});
        for (std::size_t i=0;i<std::min(rows.size(),p.at("limit").get<std::size_t>());++i) {
            const auto& x=rows[i]; entries.push_back({{"snapshotId",x[0]},{"revision",std::to_string(x[1].get<std::int64_t>())},
                                                  {"reason",x[2]},{"locked",x[3]==1},{"manifestHash",x[4]}});
        }
        return {{"snapshots",entries},{"nextAfterId",rows.size()>entries.size()?entries.back().at("snapshotId"):Json(nullptr)}};
    }
    if (op=="document.proposal.read") return proposal_status(p);
    if (op=="request.lookup") {
        const auto rows=store_.query("SELECT op,result_json FROM requests WHERE request_id=?", {p.at("targetRequestId")});
        if (rows.empty()) return {{"status","not_found"}};
        return {{"status","SUCCEEDED"},{"op",rows[0][0]},{"result",parse(text(rows[0][1]))},{"error",nullptr}};
    }
    if (op=="asset.read") {
        const auto id=text(p.at("assetId"));
        if (format_ == 2 && p.contains("snapshotId")) {
            Transaction view(store_,Transaction::Access::read);
            const auto state = load_state(text(p.at("snapshotId")));
            require(state.assets.contains(id), "NOT_FOUND");
            auto data = asset_metadata(id,state.asset_versions.at(id).version);
            data["headRevision"] = std::to_string(store_.scalar("SELECT revision FROM snapshots WHERE snapshot_id=?", {p.at("snapshotId")}).get<std::int64_t>());
            return data;
        }
        require(!store_.query("SELECT asset_id FROM asset_heads WHERE asset_id=?", {id}).empty(),"NOT_FOUND");
        return asset_metadata(id);
    }
    if (op=="asset.list") {require(format_==2,"FORMAT_UPGRADE_REQUIRED");return list_assets(p);}
    if (op=="references.read")return read_references(p);
    throw Error("INVALID_MESSAGE");
}
std::optional<Json> Session::prepare_authoring(const Json& request, State& before, Json& operations) {
    const auto& p = request.at("params");
    require(!mixed_authoring_project(), "UNSUPPORTED_SCHEMA");
    const auto base = decimal(request.at("expectedRevision"));
    if (text(p.at("expectedRegistryHash")) != author_registry_hash()) throw Error("REGISTRY_MISMATCH");
    const auto current_revision = std::to_string(head());
    const auto conflict = [&](Json conflicts, const char* reason) -> std::optional<Json> {
        return Json{{"status", "conflict"}, {"proposalId", nullptr}, {"baseRevision", text(request.at("expectedRevision"))},
                    {"currentRevision", current_revision}, {"reason", reason}, {"conflicts", std::move(conflicts)},
                    {"registryHash", author_registry_hash()}, {"scope", p.at("scope")}, {"diagnostics", Json::array()}};
    };
    require(p.at("changes").is_array() && !p.at("changes").empty(), "INVALID_MESSAGE");
    require(p.at("changes").size() <= 64, "LIMIT_EXCEEDED");
    require(p.at("scope").is_object() && p.at("scope").contains("documentIds") &&
            p.at("scope").at("documentIds").is_array() && !p.at("scope").at("documentIds").empty(), "INVALID_MESSAGE");
    require(!p.at("scope").contains("nodeIds") || p.at("scope").at("nodeIds").empty(), "UNSUPPORTED_SCHEMA");
    std::set<std::string> scope_documents, scope_objects;
    for (const auto& id : p.at("scope").at("documentIds")) scope_documents.insert(text(id));
    if (p.at("scope").contains("objectIds"))
        for (const auto& id : p.at("scope").at("objectIds")) scope_objects.insert(text(id));
    for (const Json& change : p.at("changes")) {
        require(change.is_object() && change.contains("documentId") && change.contains("fieldPath") &&
                change.contains("expectedValue") && change.contains("value"), "INVALID_MESSAGE");
        require(scope_documents.contains(text(change.at("documentId"))), "INVALID_REFERENCE");
        if (change.contains("objectId") && !change.at("objectId").is_null() && p.at("scope").contains("objectIds"))
            require(scope_objects.contains(text(change.at("objectId"))), "INVALID_REFERENCE");
    }
    before = load_state();
    if (base != static_cast<std::uint64_t>(head()))
        return conflict(authoring_conflicts(request, before, current_revision, "BASE_REVISION_MISMATCH"), "BASE_REVISION_MISMATCH");
    State candidate = before;
    operations = Json::array();
    for (const Json& change : p.at("changes")) {
        const auto document_id = text(change.at("documentId"));
        const auto field_path = text(change.at("fieldPath"));
        require(!field_path.empty() && field_path.front() != '/' && field_path.size() <= 256, "INVALID_PATH");
        const auto conflict_item = [&](const char* reason) {
            Json single = request;
            single["params"]["changes"] = Json::array({change});
            return authoring_conflicts(single, candidate, current_revision, reason).at(0);
        };
        const auto found = candidate.documents.find(document_id);
        if (found == candidate.documents.end())
            return conflict(Json::array({conflict_item("DOCUMENT_NOT_FOUND")}), "DOCUMENT_NOT_FOUND");
        const Document& document = found->second;
        if (!scene3d_model::supports(document)) throw Error("UNSUPPORTED_SCHEMA");
        if (change.contains("documentVersion") && text(change.at("documentVersion")) != document.version)
            return conflict(Json::array({conflict_item("DOCUMENT_VERSION_MISMATCH")}), "DOCUMENT_VERSION_MISMATCH");
        std::string path;
        if (change.contains("objectId") && !change.at("objectId").is_null()) {
            const auto object_id = text(change.at("objectId"));
            require(uuid(object_id), "INVALID_MESSAGE");
            bool object_found = false;
            for (std::size_t index = 0; index < document.body.at("objects").size(); ++index) {
                if (document.body.at("objects").at(index).at("id") == object_id) {
                    path = "/objects/" + std::to_string(index) + "/" + field_path;
                    object_found = true;
                    break;
                }
            }
            if (!object_found) return conflict(Json::array({conflict_item("OBJECT_NOT_FOUND")}), "OBJECT_NOT_FOUND");
        } else path = "/" + field_path;
        const auto registered_unit = scene3d_model::field_unit(document, path);
        if (change.contains("unit")) {
            if (!registered_unit.has_value() || text(change.at("unit")) != *registered_unit)
                throw Error("UNIT_MISMATCH");
        }
        const auto parts = scene3d_model::field_path(document, path, false);
        const Json* current_value = json_at_path(const_cast<Document&>(document).body, parts);
        const auto& expected = change.at("expectedValue");
        if ((current_value && *current_value != expected) || (!current_value && !expected.is_null()))
            return conflict(Json::array({conflict_item("EXPECTED_VALUE_MISMATCH")}), "EXPECTED_VALUE_MISMATCH");
        const Json operation = {{"kind", "set_field"}, {"documentId", document_id}, {"path", path}, {"value", change.at("value")}};
        operations.push_back(operation);
        apply_operations(candidate, Json::array({operation}));
    }
    return std::nullopt;
}

Json Session::proposal_status(const Json& params) {
    const auto id = text(params.at("proposalId"));
    const auto found = proposals_.find(id);
    if (found == proposals_.end()) throw Error("PROPOSAL_EXPIRED");
    const auto now = std::chrono::steady_clock::now();
    if (found->second.expires <= now) {
        proposals_.erase(found);
        throw Error("PROPOSAL_EXPIRED");
    }
    const auto& proposal = found->second;
    const auto current = head();
    const bool conflict = proposal.base != current;
    Json data = {{"status", conflict ? "conflict" : proposal.validated.empty() ? "proposed" : "validated"},
                 {"proposalId", id}, {"baseRevision", std::to_string(proposal.base)},
                 {"currentRevision", std::to_string(current)}, {"proposalHash", proposal.digest},
                 {"validatedHash", proposal.validated.empty() ? Json(nullptr) : Json(proposal.validated)},
                 {"registryHash", proposal.registry_hash},
                 {"expiresInSeconds", std::max<std::int64_t>(0, std::chrono::duration_cast<std::chrono::seconds>(proposal.expires - now).count())},
                 {"normalizedOperations", proposal.operations}, {"diagnostics", Json::array()}};
    if (conflict) {
        data["reason"] = "BASE_REVISION_MISMATCH";
        if (!proposal.changes.empty()) {
            const Json request{{"expectedRevision", std::to_string(proposal.base)},
                               {"params", {{"changes", proposal.changes}}}};
            data["conflicts"] = authoring_conflicts(request, const_cast<Session*>(this)->load_state(), std::to_string(current), "BASE_REVISION_MISMATCH");
        } else {
            data["conflicts"] = Json::array();
            for (const auto& operation : proposal.operations)
                if (operation.contains("documentId"))
                    data["conflicts"].push_back({{"documentId", operation.at("documentId")},
                        {"objectId", nullptr}, {"fieldPath", operation.value("path", "")},
                        {"baseRevision", std::to_string(proposal.base)}, {"currentRevision", std::to_string(current)}});
        }
    }
    return data;
}

bool Session::mixed_authoring_project() const {
    const auto state = const_cast<Session*>(this)->load_state();
    bool has_scene3d = false, has_other = false;
    for (const auto& [id, document] : state.documents) {
        if (scene3d_model::supports(document)) has_scene3d = true;
        else if (document.kind == "graph" || document.kind == "scene" || document.kind == "prefab" ||
                 map_model::supports(document) || export_config(document)) has_other = true;
    }
    return has_scene3d && has_other;
}

std::string Session::operate(const Json& r, const std::string& digest, const Control& control) {
    const auto op=text(r.at("op")); const auto& p=r.at("params");
    if (op.starts_with("project.upgrade.")) return upgrade(r,digest,control);
    if (op == "snapshot.capture" || op == "snapshot.retain" || op == "snapshot.release") {
        require(format_ == 2, "FORMAT_UPGRADE_REQUIRED"); writable();
        if (op == "snapshot.capture" || op == "snapshot.retain") {
            Transaction transaction(store_);
            if (op == "snapshot.capture") expected(r);
            auto state=op=="snapshot.capture"?load_state():load_state(text(p.at("snapshotId")));
            control.checkpoint(); control.commit_gate();
            const auto id=op=="snapshot.capture"?snapshot(state,head(),"edit"):text(p.at("snapshotId"));
            const auto consumer=random_uuid();
            store_.run("INSERT INTO snapshot_consumers VALUES(?,?,?,?,?)", {consumer,id,r.at("requestId"),p.at("purpose"),now_ms()});
            auto result=envelope(r,{{"snapshotId",id},{"consumerId",consumer},{"projectId",project_},{"branchId",branch_},
                {"manifestFormat",state.format},
                {"headRevision",std::to_string(store_.scalar("SELECT revision FROM snapshots WHERE snapshot_id=?",{id}).get<std::int64_t>())},
                {"manifestHash",store_.scalar("SELECT manifest_hash FROM snapshots WHERE snapshot_id=?",{id})},
                {"schemaCatalogHash",store_.scalar("SELECT schema_catalog_hash FROM snapshots WHERE snapshot_id=?",{id})}});
            save_request(r,digest,result); transaction.commit(); return result;
        }
        const auto rows=store_.query("SELECT consumer_id FROM snapshot_consumers WHERE consumer_id=?",{p.at("consumerId")});
        auto result=envelope(r,{{"released",!rows.empty()}});
        control.checkpoint(); control.commit_gate(); Transaction transaction(store_);
        store_.run("DELETE FROM snapshot_consumers WHERE consumer_id=?",{p.at("consumerId")});
        save_request(r,digest,result);transaction.commit();return result;
    }
    if (op=="scene3d.object.add" || op=="scene3d.object.remove" || op=="scene3d.resource.attach") {
        writable();
        const auto request_id = text(r.at("requestId"));
        // 重放先于一切状态判断：同一 requestId 与同一规范请求只回原收据，内容不同按幂等冲突拒绝。
        if (volatile_requests_.contains(request_id)) {
            const auto& cached = volatile_requests_.at(request_id);
            require(cached.digest == digest, "IDEMPOTENCY_CONFLICT");
            if (cached.proposal.empty()) return cached.result;
            require(proposals_.contains(cached.proposal), "PROPOSAL_EXPIRED");
            return cached.result;
        }
        // 与 authoring.change.propose 共用同一套前置：混合工程不支持，注册哈希须等于当前作者注册。
        require(!mixed_authoring_project(), "UNSUPPORTED_SCHEMA");
        require(text(p.at("expectedRegistryHash")) == author_registry_hash(), "REGISTRY_MISMATCH");
        const auto base = decimal(r.at("expectedRevision"));
        const auto current_revision = std::to_string(head());
        const auto conflict = [&](Json data) -> std::string {
            data["status"] = "conflict";
            data["proposalId"] = nullptr;
            data["baseRevision"] = text(r.at("expectedRevision"));
            data["currentRevision"] = current_revision;
            data["registryHash"] = author_registry_hash();
            data["diagnostics"] = Json::array();
            auto result = envelope(r, data);
            if (result.size() > 3145728) throw Error("LIMIT_EXCEEDED");
            volatile_requests_.emplace(request_id, Cached{digest, result, ""});
            return result;
        };
        const auto unchanged = [&](Json data) -> std::string {
            data["status"] = "unchanged";
            data["proposalId"] = nullptr;
            data["baseRevision"] = text(r.at("expectedRevision"));
            data["currentRevision"] = current_revision;
            data["registryHash"] = author_registry_hash();
            data["diagnostics"] = Json::array();
            auto result = envelope(r, data);
            if (result.size() > 3145728) throw Error("LIMIT_EXCEEDED");
            volatile_requests_.emplace(request_id, Cached{digest, result, ""});
            return result;
        };
        if (base != static_cast<std::uint64_t>(head())) {
            Json data = {{"reasonCode", "BASE_REVISION_MISMATCH"}};
            if (op == "scene3d.object.remove") data["objectId"] = p.at("objectId");
            if (op == "scene3d.resource.attach") data["resourceId"] = p.at("assetId");
            return conflict(std::move(data));
        }
        auto state = load_state();
        const auto document_id = text(p.at("documentId"));
        const auto found = state.documents.find(document_id);
        require(found != state.documents.end() && scene3d_model::supports(found->second), "UNSUPPORTED_SCHEMA");
        Document candidate = found->second;
        Json operations = Json::array();
        // 成功回执与 conflict / unchanged 一样带 status；unchanged 分支会覆盖为 unchanged。
        Json extra = {{"status", "proposed"}};
        if (op == "scene3d.object.add") {
            const Json& object = p.at("object");
            // 请求自身是否合法先于与工程状态有关的判断：未知字段、缺字段稳定走 SCENE3D_SCHEMA。
            scene3d_model::validate_object(object);
            const auto object_id = text(object.at("id"));
            for (const Json& existing : candidate.body.at("objects"))
                if (existing.at("id") == object_id)
                    return conflict(Json{{"reasonCode", "OBJECT_ALREADY_EXISTS"}, {"objectId", object_id}});
            if (object.at("kind") == "model") {
                // 合同约定缺失资源用专用错误码；先于整体规范化，避免被语义检查改报成引用错误。
                const auto resource_id = text(object.at("model").at("resourceId"));
                bool resource_found = false;
                for (const Json& resource : candidate.body.at("resources"))
                    if (resource.at("id") == resource_id) resource_found = true;
                if (!resource_found) throw Error("SCENE3D_RESOURCE_MISSING");
            }
            candidate.body["objects"].push_back(object);
            scene3d_model::canonicalize(candidate);
            for (std::size_t index = 0; index < candidate.body.at("objects").size(); ++index)
                if (candidate.body.at("objects").at(index).at("id") == object_id) {
                    extra["objectId"] = object_id;
                    extra["index"] = index;
                    break;
                }
            operations = Json::array({{{"kind", "set_field"}, {"documentId", document_id}, {"path", "/objects"},
                                     {"value", candidate.body.at("objects")}}});
        } else if (op == "scene3d.object.remove") {
            const auto object_id = text(p.at("objectId"));
            Json remaining = Json::array();
            bool removed = false;
            extra["removedObjectId"] = object_id;
            for (std::size_t index = 0; index < candidate.body.at("objects").size(); ++index) {
                const auto& object = candidate.body.at("objects").at(index);
                if (object.at("id") == object_id) {
                    extra["index"] = index;
                    removed = true;
                } else remaining.push_back(object);
            }
            if (!removed) return conflict(Json{{"reasonCode", "OBJECT_NOT_FOUND"}, {"objectId", object_id}});
            candidate.body["objects"] = std::move(remaining);
            scene3d_model::canonicalize(candidate);
            operations = Json::array({{{"kind", "set_field"}, {"documentId", document_id}, {"path", "/objects"},
                                     {"value", candidate.body.at("objects")}}});
        } else {
            const auto resource_id = text(p.at("assetId"));
            const auto metadata = asset_metadata(resource_id);
            require(metadata.at("metadata").at("assetType") == "model" &&
                    metadata.at("mediaType") == "model/gltf-binary", "UNSUPPORTED_SCHEMA");
            if (p.contains("expectedVersionId") && text(p.at("expectedVersionId")) != text(metadata.at("versionId")))
                return conflict(Json{{"reasonCode", "RESOURCE_VERSION_MISMATCH"}, {"resourceId", resource_id},
                    {"expectedVersion", p.at("expectedVersionId")}, {"currentVersion", metadata.at("versionId")}});
            Json resource = {{"id", resource_id}, {"version", metadata.at("versionId")},
                {"mediaType", metadata.at("mediaType")}, {"sha256", metadata.at("contentHash")},
                {"bytes", decimal(metadata.at("byteLength"))},
                {"license", {{"source", metadata.at("source").at("displayName")},
                             {"rights", metadata.at("license").at("identifier")}}}};
            extra = {{"status", "proposed"}, {"resourceId", resource_id}, {"version", resource.at("version")},
                     {"sha256", resource.at("sha256")}, {"bytes", resource.at("bytes")}, {"license", resource.at("license")}};
            bool exists = false;
            for (const Json& existing : candidate.body.at("resources")) {
                if (existing.at("id") != resource_id) continue;
                exists = true;
                // 版本不同默认 conflict；只有显式 expectedVersionId 指向当前资产版本时才更新到该版本。
                if (existing.at("version") != resource.at("version")) {
                    if (p.contains("expectedVersionId")) break;
                    return conflict(Json{{"reasonCode", "RESOURCE_VERSION_MISMATCH"}, {"resourceId", resource_id},
                        {"expectedVersion", existing.at("version")}, {"currentVersion", resource.at("version")}});
                }
                // 版本相同才算 unchanged，且摘要、字节数、许可都必须一致。
                if (existing.at("sha256") != resource.at("sha256"))
                    return conflict(Json{{"reasonCode", "RESOURCE_HASH_MISMATCH"}, {"resourceId", resource_id},
                        {"expectedSha256", existing.at("sha256")}, {"currentSha256", resource.at("sha256")}});
                if (existing.at("bytes") != resource.at("bytes"))
                    return conflict(Json{{"reasonCode", "RESOURCE_BYTES_MISMATCH"}, {"resourceId", resource_id}});
                if (existing.at("license") != resource.at("license"))
                    return conflict(Json{{"reasonCode", "RESOURCE_LICENSE_MISMATCH"}, {"resourceId", resource_id}});
                extra["status"] = "unchanged";
                return unchanged(extra);
            }
            if (!exists) candidate.body["resources"].push_back(resource);
            else for (Json& existing : candidate.body["resources"])
                if (existing.at("id") == resource_id) existing = resource;
            scene3d_model::canonicalize(candidate);
            operations = Json::array({{{"kind", "set_field"}, {"documentId", document_id}, {"path", "/resources"},
                                     {"value", candidate.body.at("resources")}}});
        }
        Json proposal_request = r;
        proposal_request["op"] = "document.propose";
        proposal_request["params"] = {{"operations", operations}};
        auto result = parse(operate(proposal_request, digest, control));
        result["op"] = op;
        result["data"].update(extra);
        auto output = result.dump();
        if (volatile_requests_.contains(request_id)) volatile_requests_.at(request_id).result = output;
        return output;
    }
    if (op=="authoring.change.propose" || op=="document.propose" || op=="document.validate") {
        writable(); expire_proposals();
        const auto request_id=text(r.at("requestId"));
        if (volatile_requests_.contains(request_id)) {
            const auto& cached=volatile_requests_.at(request_id);
            require(cached.digest==digest,"IDEMPOTENCY_CONFLICT");
            if(cached.proposal.empty())return cached.result;
            require(proposals_.contains(cached.proposal),"PROPOSAL_EXPIRED"); return cached.result;
        }
        Json data; std::string id;
        if (op=="authoring.change.propose" || op=="document.propose") {
            require(!mixed_authoring_project(),"UNSUPPORTED_SCHEMA");
            require(proposals_.size()<8,"LIMIT_EXCEEDED");
            std::size_t size=p.at(op=="authoring.change.propose"?"changes":"operations").dump().size();
            for (const auto& [key,prop]:proposals_) size+=prop.operations.dump().size();
            require(size<=8388608,"LIMIT_EXCEEDED");
            State before;
            Json normalized;
            if (op=="authoring.change.propose") {
                auto conflict=prepare_authoring(r,before,normalized);
                if(conflict) {
                    auto result=envelope(r,*conflict);
                    if(result.size()>3145728)throw Error("LIMIT_EXCEEDED");
                    volatile_requests_.emplace(request_id,Cached{digest,result,""});
                    return result;
                }
            } else normalized=p.at("operations");
            expected(r);
            id=random_uuid();
            for (auto& operation:normalized) if(operation.contains("metadata"))
                operation["metadata"]["logicalPath"]=logical_path(text(operation.at("metadata").at("logicalPath"))).normalized;
            Proposal prop{id,hash(normalized.dump()),"",head(),normalized,Json::object(),std::chrono::steady_clock::now()+std::chrono::minutes(10)};
            if(op=="authoring.change.propose")prop.changes=p.at("changes");
            prop.registry_hash=author_registry_hash();
            for (std::size_t i=0;i<normalized.size();++i) prop.planned_versions.push_back(random_uuid());
            auto state=op=="authoring.change.propose"?before:load_state(); apply_proposal(state,normalized,prop.planned_versions);
            data={{"proposalId",id},{"baseRevision",std::to_string(prop.base)},{"proposalHash",prop.digest},
                  {"normalizedOperations",normalized},{"diagnostics",Json::array()},{"registryHash",prop.registry_hash},
                  {"pathKeyVersion",path_key_version}};
            if(op=="authoring.change.propose") {
                data["status"]="proposed";
                data["scope"]=p.at("scope");
                data["diff"]=authoring_diff(before,state,p.at("changes"));
                data["expiresInSeconds"]=std::max<std::int64_t>(0,std::chrono::duration_cast<std::chrono::seconds>(prop.expires-std::chrono::steady_clock::now()).count());
                if(data["diff"].dump().size()>1048576)throw Error("LIMIT_EXCEEDED");
            }
            if (format_==2) {
                data["assetPlans"]=Json::array();
                for (const auto& [asset_id,asset]:state.asset_versions)
                    if (std::find(prop.planned_versions.begin(),prop.planned_versions.end(),asset.version)!=prop.planned_versions.end())
                        data["assetPlans"].push_back({{"proposedAssetId",asset_id},{"plannedVersionId",asset.version}});
            }
            proposals_.emplace(id,std::move(prop));
        } else {
            id=text(p.at("proposalId")); require(proposals_.contains(id),"PROPOSAL_EXPIRED");
            auto& prop=proposals_.at(id); require(prop.digest==text(p.at("proposalHash")),"PROPOSAL_EXPIRED");
            require(prop.registry_hash==author_registry_hash(),minimum_registry(load_state())==ModelRegistry::scene3d?"REGISTRY_MISMATCH":"VERSION_MISMATCH");
            auto state=load_state(); const auto before=state; apply_proposal(state,prop.operations,prop.planned_versions); validate_state(state,settings_);
            record_identities(before,state,head(),false,true);
            prop.validated=hash(Json{{"proposalId",id},{"proposalHash",prop.digest},{"baseRevision",std::to_string(prop.base)},
                {"registryHash",prop.registry_hash}}.dump());
            Json assets=Json::array(); for (const auto& asset:state.assets) assets.push_back(asset);
            data={{"validatedHash",prop.validated},{"baseRevision",std::to_string(prop.base)},
                  {"diagnostics",Json::array()},{"requiredAssets",assets},{"registryHash",prop.registry_hash},
                  {"readSet",Json::array()},{"writeSet",Json::array()}};
            for (const auto& operation:prop.operations) {
                if (operation.contains("documentId")) data["writeSet"].push_back({{"documentId",operation.at("documentId")},
                    {"path",operation.value("path",std::string(""))}});
                else if (operation.contains("assetId")) data["writeSet"].push_back({{"assetId",operation.at("assetId")}});
            }
            for (const auto& [document_id,document]:before.documents) data["readSet"].push_back({{"documentId",document_id},{"versionId",document.version}});
        }
        auto result=envelope(r,data);
        std::size_t memory=result.size()+request_id.size()+digest.size()+id.size();
        for(const auto& [key,prop]:proposals_) {
            memory+=prop.operations.dump().size()+prop.id.size()+prop.digest.size()+prop.validated.size()+prop.registry_hash.size();
            for(const auto& version:prop.planned_versions)memory+=version.size();
        }
        for(const auto& [key,cached]:volatile_requests_)memory+=key.size()+cached.digest.size()+cached.proposal.size()+cached.result.size();
        if(memory>8388608 || result.size()>3145728) {
            if(op!="document.validate")proposals_.erase(id);
            throw Error("LIMIT_EXCEEDED");
        }
        volatile_requests_.emplace(request_id,Cached{digest,result,id}); return result;
    }
    if (op=="document.commit") {
        expire_proposals(); expected(r); const auto id=text(p.at("proposalId"));
        require(proposals_.contains(id),"PROPOSAL_EXPIRED"); const auto prop=proposals_.at(id);
        require(!prop.validated.empty() && prop.validated==text(p.at("validatedHash")),"PROPOSAL_EXPIRED");
        require(prop.registry_hash==author_registry_hash(),minimum_registry(load_state())==ModelRegistry::scene3d?"REGISTRY_MISMATCH":"VERSION_MISMATCH");
        auto next=load_state(); apply_proposal(next,prop.operations,prop.planned_versions);
        auto result=commit(r,digest,std::move(next),"edit",control,"",[&](std::int64_t){adopt_uploads(prop.operations);});
        proposals_.erase(id); return result;
    }
    if (op=="history.undo" || op=="history.redo") {
        writable(); expected(r); const bool redo=op=="history.redo";
        const auto rows=store_.query(redo?
            "SELECT t.transaction_id,t.forward_json FROM history_entries h JOIN transactions t USING(transaction_id) "
            "WHERE h.applied=0 ORDER BY h.slot ASC LIMIT 1":
            "SELECT t.transaction_id,t.inverse_json FROM history_entries h JOIN transactions t USING(transaction_id) "
            "WHERE h.applied=1 ORDER BY h.slot DESC LIMIT 1");
        require(!rows.empty(),"HISTORY_EMPTY"); const auto changes=parse(text(rows[0][1]));
        auto next=load_state();
        for (auto i=changes.at("documentHeads").begin();i!=changes.at("documentHeads").end();++i) {
            if (i.value().is_null()) next.documents.erase(i.key());
            else next.documents[i.key()]=load_version(i.key(),text(i.value()));
        }
        for (auto i=changes.at("assetHeads").begin();i!=changes.at("assetHeads").end();++i) {
            if (format_ == 1) {
                if (i.value().get<bool>()) next.assets.insert(i.key()); else next.assets.erase(i.key());
            } else if (changes.value("dataVersion",1) == 2) {
                if (i.value().is_null()) {next.assets.erase(i.key());next.asset_versions.erase(i.key());next.asset_types.erase(i.key());}
                else {
                    auto asset = load_asset_version(i.key(),text(i.value()));
                    next.assets.insert(i.key());next.asset_types[i.key()]=text(asset.metadata.at("assetType"));
                    next.asset_versions[i.key()]=std::move(asset);
                }
            } else {
                if (!i.value().get<bool>()) {next.assets.erase(i.key());next.asset_versions.erase(i.key());next.asset_types.erase(i.key());}
                else {
                    const auto mapped = store_.query("SELECT generated_id FROM format_migration_maps WHERE map_kind='asset_initial_version' AND source_stable_id=?", {i.key()});
                    require(mapped.size()==1,"MIGRATION_MAP_MISSING");
                    auto asset=load_asset_version(i.key(),text(mapped[0][0]));
                    next.assets.insert(i.key());next.asset_types[i.key()]=text(asset.metadata.at("assetType"));next.asset_versions[i.key()]=std::move(asset);
                }
            }
        }
        if (format_==2) next=upgrade_legacy_state(std::move(next));
        if(changes.contains("schemaCatalogHash")) {
            // 先按原事务记录的登记验证重建状态，再由普通提交路径为新快照选表。
            require(changes.at("schemaCatalogHash").is_string(),"DATABASE_CORRUPT");
            const auto original=registry_from_hash(text(changes.at("schemaCatalogHash")));
            require(original.has_value(),"UNSUPPORTED_SCHEMA");
            require(*original==minimum_registry(next,*original),"DATABASE_CORRUPT");
            validate_state(next,settings_,*original);
        } else require(!includes_maps(minimum_registry(next)),"DATABASE_CORRUPT");
        return commit(r,digest,std::move(next),redo?"redo":"undo",control,text(rows[0][0]));
    }
    if (op=="snapshot.restore") return commit(r,digest,upgrade_legacy_state(load_state(text(p.at("snapshotId")))),"restore",control);
    if (op.starts_with("asset.upload_") || op=="asset.attach") return asset_command(r,digest,control);
    if (op.starts_with("maintenance.") || op=="snapshot.pin" || op=="project.flush")
        return maintenance(r,digest,control);
    if (op=="project.close") {
        const auto revision=head(); control.checkpoint();
        auto result=envelope(r,{{"closed",true},{"lastDurableRevision",std::to_string(revision)}});
        asset_reads_.clear();store_.close();project_read_fence_.reset();location_.reset(); project_.clear(); branch_.clear(); settings_.clear();
        proposals_.clear(); volatile_requests_.clear(); asset_reads_.clear();upgrade_plan_.reset();format_=1;
        read_only_=Json::array(); recovery_required_=false; return result;
    }
    return envelope(r,query(r,control));
}
std::string Session::execute(const std::string& raw, const Control& control) {
    Json r=parse(raw); request_check(r); control.checkpoint(); const auto digest=hash(raw); const auto op=text(r.at("op"));
    try {
        if(op=="schema.catalog.list")return envelope(r,list_models(r.at("params")));
        if(op=="schema.describe")return envelope(r,describe_model(text(r.at("params").at("kind")),r.at("params").at("schemaVersion").get<int>()));
        if (op=="core.capabilities") {
            Json response={
            {"abiVersion",65536},{"protocolVersion","1.0"},{"formatVersion",1},{"hashVersion","gg-json-v1"},
            {"schemaVersions",{{"scene",1},{"project.settings",1}}},
            {"limits",{{"tasks",32},{"chunkBytes",1048576},{"documents",500},{"assetBytes",67108864}}},
            {"capabilities",{{"localCore",true},{"cloud",false},{"gui",false},{"engineImport",false},{"lanSync",false},{"gameExport",false}}}};
            if(r.at("params").contains("includeNodeCatalogs"))response["nodeCatalogs"]=node_catalogs();
            return envelope(r,response);
        }
        if (op=="project.create") {
            if(is_open()) {
                const auto prior=store_.query("SELECT request_hash,result_json FROM requests WHERE request_id=? AND op='project.create'", {r.at("requestId")});
                require(!prior.empty(),"PROJECT_BUSY");require(prior[0][0]==digest,"IDEMPOTENCY_CONFLICT");return text(prior[0][1]);
            }
            return create(r,digest,control);
        }
        if (op=="project.open") {
            require(!is_open(),"PROJECT_BUSY"); const auto& p=r.at("params"); const bool ro=p.at("mode")=="read_only";
            location_=root_.project(text(p.at("directory")),false,!ro);
            try {
                if(ro)project_read_fence_=location_->maintenance_fence(false);
                store_.open(location_->database,false,ro); if(ro)read_only_.push_back("HOST_READ_ONLY"); open_metadata();
                require(format_ == 1 || r.at("protocolVersion") == "1.1", "FORMAT_UPGRADE_REQUIRED");
                return envelope(r,{{"projectId",project_},{"branchId",branch_},{"headRevision",std::to_string(head())},
                    {"recoverySummary",{{"strategy","sqlite_wal"},{"status","opened"}}},{"readOnlyReasons",read_only_}});
            } catch (...) {store_.close();project_read_fence_.reset();location_.reset();read_only_=Json::array();throw;}
        }
        if (op=="project.create.capabilities") return envelope(r,creation_capabilities(registry_hash(ModelRegistry::public_offline)));
        require(is_open(),"NOT_FOUND"); require(r.at("projectId")==project_,"PERMISSION_DENIED");
        require(format_ == 1 || r.at("protocolVersion") == "1.1", "FORMAT_UPGRADE_REQUIRED");
        const auto prior=store_.query("SELECT request_hash,result_json FROM requests WHERE request_id=?", {r.at("requestId")});
        if (!prior.empty()) {require(prior[0][0]==digest,"IDEMPOTENCY_CONFLICT");return text(prior[0][1]);}
        if (volatile_requests_.contains(text(r.at("requestId"))))
            require(volatile_requests_.at(text(r.at("requestId"))).digest==digest,"IDEMPOTENCY_CONFLICT");
        return operate(r,digest,control);
    } catch (const Error& e) {
        if (e.code=="IO_ERROR" || e.code=="STORAGE_FULL" || e.code=="DATABASE_CORRUPT") recovery_required_=true;
        throw;
    }
}
}


