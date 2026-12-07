// 资源采纳只是普通提案中的操作；READY上传不提前成为活跃资产。
#include "core/application/session.hpp"
#include "core/assets/logical_path.hpp"
#include "core/assets/metadata.hpp"
#include "contracts.hpp"
#include "engine3d/scene3d.hpp"
#include <algorithm>
#include <cctype>
#include <set>
#include <vector>

namespace gg {
namespace {
std::string logical_key(const std::string& value) {
    return logical_path(value).key;
}
std::vector<std::uint8_t> read_model_bytes(Store& store, const std::string& upload_id) {
    const auto rows = store.query("SELECT u.blob_id,b.expected_size FROM uploads u JOIN blob_objects b USING(blob_id) "
                                  "WHERE u.upload_id=? AND u.state='READY' AND b.state='READY'", {upload_id});
    require(rows.size() == 1, "UPLOAD_INCOMPLETE");
    const auto blob_id = text(rows[0][0]);
    const auto expected_size = rows[0][1].get<std::uint64_t>();
    std::vector<std::uint8_t> bytes;
    std::uint64_t offset = 0;
    while (offset < expected_size) {
        const auto block = store.query("SELECT data FROM blob_chunks WHERE blob_id=? AND byte_offset=?", {blob_id, offset});
        require(block.size() == 1, "UPLOAD_INCOMPLETE");
        const auto data = text(block[0][0]);
        require(!data.empty() && data.size() <= expected_size - offset, "UPLOAD_INCOMPLETE");
        bytes.insert(bytes.end(), data.begin(), data.end());
        offset += data.size();
    }
    require(bytes.size() == expected_size, "UPLOAD_INCOMPLETE");
    return bytes;
}

void check_metadata(const Json& metadata,const AssetVersion& asset,const AssetVersion* previous,bool content_changed) {
    validate_asset_metadata(metadata);
    const auto& provenance=metadata.at("provenance");
    require(provenance.at("sourceHash")==asset.content_hash,"HASH_MISMATCH");
    require(provenance.at("sourceName")==asset.source.at("displayName") && provenance.at("licenseId")==asset.license.at("identifier"),"PROVENANCE_REVIEW_REQUIRED");
    if(asset.license.at("status")=="unknown")require(provenance.at("commercialUse")=="unknown","PROVENANCE_REVIEW_REQUIRED");
    if (metadata.at("assetType") == "model") {
        // metadataHash 是预检对 GLB JSON 元数据计算的摘要，不能用摘要其余字段重算；这里只约束原件摘要等于资产内容。
        require(metadata.at("model").at("originalHash") == asset.content_hash, "HASH_MISMATCH");
    }
    if (previous) {
        const auto& old=previous->metadata.at("provenance");
        if (!content_changed) require(provenance==old,"PROVENANCE_REVIEW_REQUIRED");
        if (old.at("commercialUse")=="unknown") require(provenance.at("commercialUse")=="unknown","PROVENANCE_REVIEW_REQUIRED");
    }
}
}
void Session::apply_proposal(State& state,const Json& operations,const std::vector<std::string>& versions) {
    require(versions.size()==operations.size(),"INVALID_MESSAGE");
    for (std::size_t index=0;index<operations.size();++index) {
        const auto& operation=operations[index];const auto kind=text(operation.at("kind"));
        if (operation.contains("documentId")) {apply_operations(state,Json::array({operation}));continue;}
        require(format_==2,"FORMAT_UPGRADE_REQUIRED");
        std::string id;AssetVersion asset;const AssetVersion* old=nullptr;
        if (kind!="attach_asset") {
            id=text(operation.at("assetId"));require(state.asset_versions.contains(id),"NOT_FOUND");
            old=&state.asset_versions.at(id);
            require(old->version==text(operation.at("expectedVersionId")),"VERSION_MISMATCH");asset=*old;
        }
        if (kind=="delete_asset") {state.assets.erase(id);state.asset_types.erase(id);state.asset_versions.erase(id);continue;}
        const bool upload=kind=="attach_asset" || kind=="replace_asset_content";
        if (upload) {
            const auto rows=store_.query("SELECT u.asset_id,u.media_type,u.source_json,u.license_json,b.content_hash,b.expected_size "
                "FROM uploads u JOIN blob_objects b USING(blob_id) WHERE u.upload_id=? AND u.state='READY' AND b.state='READY'",
                {operation.at("uploadId")});
            require(rows.size()==1,"UPLOAD_INCOMPLETE");const auto& row=rows[0];
            if (kind=="attach_asset") {id=text(row[0]);require(!state.assets.contains(id),"INVALID_REFERENCE");}
            asset.content_hash=text(row[4]);asset.bytes=row[5].get<std::uint64_t>();asset.media_type=text(row[1]);
            asset.source=parse(text(row[2]));asset.license=parse(text(row[3]));
        } else require(kind=="set_asset_metadata","INVALID_MESSAGE");
        asset.version=versions[index];asset.metadata=operation.at("metadata");
        asset.metadata["logicalPath"]=logical_path(text(asset.metadata.at("logicalPath"))).normalized;
        if (asset.metadata.at("assetType") == "model") {
            // model 资产的预检摘要只由引擎按实际内容生成：有新内容就重新预检，
            // 只改元数据时必须沿用上一版本的摘要，非 model 资产不能靠改元数据变成 model。
            if (upload) {
                require(asset.media_type == "model/gltf-binary", "TYPE_MISMATCH");
                const auto bytes = read_model_bytes(store_, text(operation.at("uploadId")));
                const std::string_view byte_view(reinterpret_cast<const char*>(bytes.data()), bytes.size());
                require(hash(byte_view) == asset.content_hash, "HASH_MISMATCH");
                const auto preflight = engine3d::preflight_glb(bytes, "#/assets/" + id);
                asset.metadata["model"] = {{"originalHash", preflight.original_hash},
                    {"metadataHash", preflight.metadata_hash}, {"nodes", preflight.nodes},
                    {"meshes", preflight.meshes}, {"triangles", preflight.triangles},
                    {"hasSkin", preflight.has_skin}, {"hasAnimation", preflight.has_animation},
                    {"textureCooker", "not_required_for_static_mesh"}};
                asset.metadata["importSettings"]["values"]["sourceVersion"] = preflight.metadata.at("assetVersion");
            } else {
                require(old && old->metadata.at("assetType") == "model" &&
                        asset.metadata.at("model") == old->metadata.at("model"), "HASH_MISMATCH");
            }
        }
        asset.metadata_hash=hash(asset.metadata.dump());
        check_metadata(asset.metadata,asset,old,upload);
        state.assets.insert(id);state.asset_types[id]=text(asset.metadata.at("assetType"));state.asset_versions[id]=std::move(asset);
    }
    // 只在批次完整候选上查重，允许同一提案交换两个虚拟路径。
    std::set<std::string> paths;
    for (const auto& [id,asset]:state.asset_versions)
        require(paths.insert(logical_key(text(asset.metadata.at("logicalPath")))).second,"PATH_COLLISION");
}
void Session::adopt_uploads(const Json& operations) {
    std::set<std::string> consumed;
    for (const auto& operation:operations) if (operation.contains("uploadId") && !operation.contains("documentId")) {
        const auto upload=text(operation.at("uploadId"));require(consumed.insert(upload).second,"INVALID_REFERENCE");
        const auto target=operation.at("kind")=="attach_asset" ? store_.scalar("SELECT asset_id FROM uploads WHERE upload_id=?",{upload}) : operation.at("assetId");
        require(store_.scalar("SELECT state FROM uploads WHERE upload_id=?",{upload})=="READY","UPLOAD_INCOMPLETE");
        store_.run("UPDATE uploads SET state='ATTACHED',attachment_target_id=? WHERE upload_id=?",{target,upload});
        // 替换所用上传的候选身份永久保留，不能在之后误采纳为另一个资产。
        const auto candidate=text(store_.scalar("SELECT asset_id FROM uploads WHERE upload_id=?",{upload}));
        if (candidate!=text(target) && store_.query("SELECT stable_id FROM identities WHERE stable_id=?",{candidate}).empty())
            store_.run("INSERT INTO identities VALUES(?,'asset',?,'asset',?)",{candidate,project_,head()+1});
    }
}
}
