// 项目会话是唯一领域入口；调用由每Core的执行线程串行化。
#pragma once
#include "core/document/document.hpp"
#include "core/storage/sqlite/store.hpp"
#include "platform/platform.hpp"
#include <chrono>
#include <optional>
namespace gg {
struct Control {
    std::function<void()> checkpoint;
    std::function<void()> commit_gate;
    std::function<void(const Json&)> publish;
    std::function<bool()> sole_task;
};
struct Proposal {
    std::string id, digest, validated;
    std::int64_t base = 0;
    Json operations;
    Json changes;
    std::chrono::steady_clock::time_point expires;
    std::string registry_hash;
    std::vector<std::string> planned_versions;
};
class Session {
    RootGrant& root_;
    // 只读Core本身也可能跨请求读取旧版本，持有至其SQLite连接真正关闭。
    std::shared_ptr<void> project_read_fence_;
    Store store_;
    std::unique_ptr<ProjectLocation> location_;
    std::string project_, branch_, settings_;
    int format_ = 1;
    Json read_only_ = Json::array();
    bool recovery_required_ = false;
    std::map<std::string, Proposal> proposals_;
    struct AssetReadView {
        // 活动目录读视图同样参与跨Core/进程维护栅栏，不能只依赖本Session的计数。
        std::shared_ptr<void> maintenance;
        std::shared_ptr<Store> reader;
        std::unique_ptr<Transaction> lease;
        std::string filter_hash;
        std::int64_t revision;
        std::vector<std::pair<std::string,std::string>> versions;
        std::map<std::string,std::size_t> uses;
        std::chrono::steady_clock::time_point expires;
    };
    std::map<std::string,AssetReadView> asset_reads_;
    struct UpgradePlan {
        std::string id, hash, source_hash, migration_id;
        std::string request_id, request_hash, result;
        std::int64_t revision = 0;
        std::uint64_t required_bytes = 0;
        Json maps;
        std::map<std::string,AssetVersion> assets;
        std::chrono::steady_clock::time_point expires;
    };
    std::optional<UpgradePlan> upgrade_plan_;
    struct Cached { std::string digest, result, proposal; };
    std::map<std::string, Cached> volatile_requests_;
    void open_metadata();
    const std::string& author_registry_hash() const;
    State load_state(const std::optional<std::string>& snapshot = {});
    Document load_version(const std::string& id, const std::string& version);
    void record_identities(const State& before, const State& after, std::int64_t revision, bool restoring, bool dry_run = false);
    void insert_version(const Document& document, std::int64_t revision);
    std::string snapshot(const State& state, std::int64_t revision, const std::string& reason);
    void prune_snapshots(const std::string& keep={});
    void save_request(const Json& request, const std::string& digest, const std::string& result,
                      const Json& revision = nullptr);
    std::string commit(const Json& request, const std::string& digest, State candidate,
                       const std::string& kind, const Control& control,
                       const std::string& source = "", const std::function<void(std::int64_t)>& extra = {},
                       const std::function<void()>& before_persist = {}, const std::function<void()>& final_check = {});
    Json query(const Json& request, const Control& control);
    std::string create(const Json& request, const std::string& digest, const Control& control);
    std::string operate(const Json& request, const std::string& digest, const Control& control);
    std::string asset_command(const Json& request, const std::string& digest, const Control& control);
    void writable();
    void expected(const Json& request);
    void expire_proposals();
    std::optional<Json> prepare_authoring(const Json& request, State& before, Json& operations);
    bool mixed_authoring_project() const;
    Json proposal_status(const Json& params);
    Json asset_metadata(const std::string& id, const std::string& version = "",Store* reader=nullptr);
    AssetVersion load_asset_version(const std::string& id, const std::string& version);
    AssetVersion load_asset_version(Store& reader,const std::string& id,const std::string& version);
    void apply_proposal(State& state, const Json& operations, const std::vector<std::string>& versions);
    void adopt_uploads(const Json& operations);
    Json list_assets(const Json& params);
    Json read_references(const Json& params);
    std::string upgrade(const Json& request, const std::string& digest, const Control& control);
    std::string migration_source_hash();
    State upgrade_state(State state, const Json& maps);
    State upgrade_legacy_state(State state);
    std::string maintenance(const Json& request, const std::string& digest, const Control& control);
public:
    explicit Session(RootGrant& grant) : root_(grant) {}
    bool is_open() const { return static_cast<bool>(location_); }
    void idle() {
        const auto now=std::chrono::steady_clock::now();
        std::erase_if(asset_reads_,[&](const auto& entry){return entry.second.expires<=now;});
        if(upgrade_plan_ && upgrade_plan_->expires<=now && !upgrade_plan_->result.empty()) {
            upgrade_plan_->assets.clear();upgrade_plan_->maps=nullptr;upgrade_plan_->result.clear();
        }
    }
    std::int64_t head();
    void failed(const std::string& code) {
        if (code=="IO_ERROR" || code=="STORAGE_FULL" || code=="DATABASE_CORRUPT") recovery_required_=true;
    }
    std::string execute(const std::string& raw, const Control& control);
    std::string upload_write(const std::string& upload, std::uint64_t offset, std::string_view bytes, const Control& control);
    std::pair<std::string,std::string> blob_read(const std::string& hash, std::uint64_t offset,
                                              std::uint32_t maximum, const Control& control);
};
}
