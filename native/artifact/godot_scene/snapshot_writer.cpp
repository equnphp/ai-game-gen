#include "artifact/godot_scene/snapshot_writer.hpp"

#include "core/storage/sqlite/repository.hpp"
#include "platform/platform.hpp"

namespace gg::artifact::godot {
SceneProject emit_snapshot_scene(SnapshotReadPort& snapshot, const std::string& export_document_id,
                                 const std::function<void()>& checkpoint) {
    // 用途来自 Core 的实际消费者记录，调用方自报的用途不能扩大权限。
    require(snapshot.purpose() == "project_writer", "SNAPSHOT_CONSUMER_INVALID");
    auto project = emit_scene_project(snapshot.state(), export_document_id, checkpoint);
    // 只写快照身份和目标版本，快照消费者凭证不属于导出的工程。
    auto identity = Json::object();
    for (const auto* field : {"projectId", "branchId", "snapshotId", "headRevision", "manifestHash", "schemaCatalogHash"})
        identity[field] = snapshot.reference().at(field);
    const Json provenance = {{"snapshot", identity}, {"manifestFormat", 2},
                             {"exportDocumentId", export_document_id}, {"profileId", profile_id},
                             {"targetExactVersion", exact_version}};
    project.files.emplace("gamegen-export/source-snapshot.json", provenance.dump(2) + "\n");
    return project;
}

SceneProject read_snapshot_scene(const std::string& granted_project_root, const Json& capture,
                                 const std::string& export_document_id) {
    require(capture.at("manifestFormat") == 2, "SNAPSHOT_FORMAT_UNSUPPORTED");
    auto reference = Json::object();
    for (const auto* field : {"projectId", "branchId", "snapshotId"}) {
        const auto id = text(capture.at(field));
        require(uuid(id), "INVALID_MESSAGE");
        reference[field] = id;
    }
    (void)decimal(capture.at("headRevision"));
    reference["headRevision"] = capture.at("headRevision");
    for (const auto* field : {"manifestHash", "schemaCatalogHash"}) {
        const auto hash = text(capture.at(field));
        require(content_hash(hash), "INVALID_MESSAGE");
        reference[field] = hash;
    }
    const auto consumer = text(capture.at("consumerId"));
    require(uuid(consumer), "SNAPSHOT_CONSUMER_INVALID");
    require(uuid(export_document_id), "INVALID_MESSAGE");

    // 与 Artifact 的只读桥采用相同顺序取得目录、维护栅栏和只读事务。
    RootGrant root(granted_project_root);
    const auto location = root.current_project_read_only();
    const auto fence = location->maintenance_fence(false);
    Store store;
    store.open(location->database, false, true);
    store.verify_structure();
    Transaction view(store, Transaction::Access::read);
    const auto checkpoint = [&] { location->verify(); };
    SnapshotReadPort snapshot(store, reference, consumer, checkpoint);
    auto result = emit_snapshot_scene(snapshot, export_document_id, checkpoint);
    checkpoint();
    return result;
}
}
