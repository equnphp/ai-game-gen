#include "engine3d/runtime3d.hpp"
#include <algorithm>
#include <cmath>
#include <set>
#include <stdexcept>
#include <iostream>

namespace gg::engine3d {
namespace {
[[noreturn]] void reject(const char* code, const std::string& path) { throw SceneError(code, path); }
Vector3 vector3(const Json& value, const std::string& path) {
    if (!value.is_array() || value.size() != 3) reject("SCENE3D_SAVE_VECTOR", path);
    Vector3 result;
    for (std::size_t i = 0; i < 3; ++i) {
        if (!value[i].is_number() || !std::isfinite(value[i].get<double>())) reject("SCENE3D_SAVE_FINITE", path);
        result.value[i] = value[i].get<double>();
    }
    return result;
}
Json array3(const Vector3& value) { return Json::array({value[0], value[1], value[2]}); }
bool overlaps(const Vector3& feet, double height, double radius, const Vector3& center,
              const std::array<double, 3>& size) {
    for (std::size_t axis = 0; axis < 3; ++axis) {
        const double character_min = feet[axis] - (axis == 1 ? 0 : radius);
        const double character_max = feet[axis] + (axis == 1 ? height : radius);
        const double trigger_min = center[axis] - size[axis] / 2;
        const double trigger_max = center[axis] + size[axis] / 2;
        if (character_max <= trigger_min + 1e-9 || trigger_max <= character_min + 1e-9) return false;
    }
    return true;
}
DomainEvent event(std::uint64_t tick, std::string type, const Json& object, std::string key_id = {}) {
    DomainEvent result;
    result.tick = tick;
    result.type = std::move(type);
    result.object_id = object.at("id").get<std::string>();
    result.key_id = std::move(key_id);
    if (object.at("kind") == "checkpoint") result.order = object.at("checkpoint").at("order").get<std::uint32_t>();
    return result;
}
Json require_object(const Json& value, const std::string& path) {
    if (!value.is_object()) reject("SCENE3D_SAVE_OBJECT", path);
    return value;
}
}

Runtime::Runtime(const CompiledScene& scene, const std::optional<Json>& saved,
                             std::unique_ptr<PhysicsWorld3D> injected_world) {

    if (!scene.preimage.is_object() || scene.preimage.at("format") != "gg-scene3d-runtime/1")
        reject("SCENE3D_SNAPSHOT_FORMAT", "#/snapshot");
    if (scene.snapshot_hash.empty() || scene.snapshot_hash != hash(scene.preimage.dump()))
        reject("SCENE3D_SNAPSHOT_HASH", "#/snapshotHash");
    scene_ = scene.preimage.at("author");
    snapshot_hash_ = scene.snapshot_hash;
    world_ = world_transforms(scene_);
    gravity_y_ = scene_.at("gravity")[1].get<double>();
    move_speed_ = scene_.at("moveSpeed").get<double>();
    checkpoint_count_ = 0;
    for (const Json& object : scene_.at("objects")) {
        const auto id = object.at("id").get<std::string>();
        objects_.emplace(id, object);
        collected_[id] = false;
        open_[id] = false;
        if (object.at("kind") == "key" || object.at("kind") == "checkpoint") {
            const auto& size = object.at("trigger").at("size");
            triggers_[id] = {size[0].get<double>(), size[1].get<double>(), size[2].get<double>()};
        }
        if (object.at("kind") == "checkpoint") ++checkpoint_count_;
        if (object.at("kind") == "character") {
            character_position_ = world_.at(id).translation;
            character_rotation_ = world_.at(id).rotation;
            character_height_ = object.at("character").at("height").get<double>();
            character_radius_ = object.at("character").at("radius").get<double>();
        }
    }
    Vector3 respawn_position = character_position_;
    if (saved) {
        const Json& state = require_object(*saved, "#/save");
        if (state.value("format", "") != "gg-scene3d-save/1" || state.value("snapshotHash", "") != snapshot_hash_)
            reject("SCENE3D_SAVE_SNAPSHOT", "#/save");
        tick_ = decimal(state.at("tick"));
        sequence_ = decimal(state.at("sequence"));
        if (tick_ != sequence_) reject("SCENE3D_SAVE_SEQUENCE", "#/save/sequence");
        next_checkpoint_ = state.at("nextCheckpoint").get<std::uint32_t>();
        completed_ = state.at("completed").get<bool>();
        if (next_checkpoint_ < 1 || next_checkpoint_ > checkpoint_count_ + 1 ||
            completed_ != (next_checkpoint_ == checkpoint_count_ + 1))
            reject("SCENE3D_SAVE_CHECKPOINT", "#/save/nextCheckpoint");
        character_position_ = vector3(state.at("characterPosition"), "#/save/characterPosition");
        respawn_position = vector3(state.at("respawnPosition"), "#/save/respawnPosition");
        for (const auto& id : state.at("collected")) {
            const auto found = objects_.find(id.get<std::string>());
            if (found == objects_.end() || found->second.at("kind") != "key")
                reject("SCENE3D_SAVE_KEY", "#/save/collected/" + id.get<std::string>());
            collected_.at(id.get<std::string>()) = true;
        }
        std::set<std::string> collected_keys;
        for (const auto& [id, collected] : collected_)
            if (collected) collected_keys.insert(objects_.at(id).at("key").at("keyId").get<std::string>());
        for (const auto& id : state.at("openDoors")) {
            const auto found = objects_.find(id.get<std::string>());
            if (found == objects_.end() || found->second.at("kind") != "door" ||
                !collected_keys.contains(found->second.at("door").at("keyId").get<std::string>()))
                reject("SCENE3D_SAVE_DOOR", "#/save/openDoors/" + id.get<std::string>());
            open_.at(id.get<std::string>()) = true;
        }
        for (const auto& [id, open] : open_) {
            if (objects_.at(id).at("kind") != "door") continue;
            const auto key = objects_.at(id).at("door").at("keyId").get<std::string>();
            if (open != collected_keys.contains(key)) reject("SCENE3D_SAVE_DOOR", "#/save/openDoors/" + id);
        }
    }

    physics_ = injected_world ? std::move(injected_world) : make_jolt_world(scene_);

    for (const auto& [id, open] : open_)
        if (open) physics_->set_door_open(id, true);
    if (saved) physics_->teleport(character_position_);
    checkpoints_["respawn"] = respawn_position;
    RenderFrame initial;
    initial.tick = tick_;
    initial.sequence = sequence_;
    initial.snapshot_hash = snapshot_hash_;
    initial.character_position = character_position_;
    initial.character_rotation = character_rotation_;
    initial.next_checkpoint = next_checkpoint_;
    initial.completed = completed_;
    for (const auto& [id, object] : objects_) {
        ObjectRenderState item;
        item.object_id = id;
        item.collected = collected_.at(id);
        item.open = open_.at(id);
        item.translation = world_.at(id).translation;
        item.rotation = world_.at(id).rotation;
        item.visible = object.at("kind") != "key" || !item.collected;
        initial.objects.push_back(std::move(item));
    }
    frames_.push_back(std::move(initial));
}

Runtime::~Runtime() = default;

const std::vector<DomainEvent>& Runtime::step(const InputFrame& input) {
    try {
    if (failed_) reject("SCENE3D_RUNTIME_FAILED", "#/runtime");
    if (completed_) reject("SCENE3D_RUN_COMPLETED", "#/run");
    if (input.tick != tick_ + 1 || input.sequence != sequence_ + 1)
        reject("SCENE3D_TICK_SEQUENCE", "#/input");
    if (!std::isfinite(input.move_x) || !std::isfinite(input.move_z) ||
        std::abs(input.move_x) > 1 || std::abs(input.move_z) > 1 ||
        std::hypot(input.move_x, input.move_z) > 1.0000001)
        reject("SCENE3D_INPUT_AXES", "#/input");
        const Vector3 desired{{input.move_x * move_speed_, 0, input.move_z * move_speed_}};
        if (input.respawn) {
            character_position_ = checkpoints_.at("respawn");
            physics_->teleport(character_position_);
        } else physics_->step(desired, gravity_y_, scene3d_delta_seconds);
        const CharacterSample sample = physics_->character();
        character_position_ = sample.position;
        for (double value : character_position_.value)
            if (!std::isfinite(value)) reject("SCENE3D_CHARACTER_NONFINITE", "#/character/position");
        if (sample.max_contacts_exceeded) reject("SCENE3D_CONTACT_BUDGET", "#/character/contacts");
        std::vector<DomainEvent> candidate_events;
        auto candidate_collected = collected_;
        auto candidate_open = open_;
        auto candidate_checkpoints = checkpoints_;
        auto candidate_next = next_checkpoint_;
        bool candidate_completed = completed_;
        if (input.respawn) {
            DomainEvent respawn_event;
            respawn_event.tick = input.tick;
            respawn_event.type = "checkpoint.respawned";
            respawn_event.object_id = "";
            candidate_events.push_back(respawn_event);
        }
        for (const auto& [id, object] : objects_) {
            if (object.at("kind") != "key" || candidate_collected.at(id) ||
                !overlaps(character_position_, character_height_, character_radius_, world_.at(id).translation, triggers_.at(id))) continue;
            candidate_collected.at(id) = true;
            candidate_events.push_back(event(input.tick, "key.collected", object, object.at("key").at("keyId").get<std::string>()));
        }
        for (const auto& [id, object] : objects_) {
            if (object.at("kind") != "door") continue;
            const auto key = object.at("door").at("keyId").get<std::string>();
            bool has_key = false;
            for (const auto& [key_id, key_object] : objects_)
                if (key_object.at("kind") == "key" && key_object.at("key").at("keyId") == key && candidate_collected.at(key_id)) has_key = true;
            if (has_key && !candidate_open.at(id)) {
                candidate_open.at(id) = true;
                physics_->set_door_open(id, true);
                candidate_events.push_back(event(input.tick, "door.unlocked", object, key));
            }
        }
        for (const auto& [id, object] : objects_) {
            if (object.at("kind") != "checkpoint" || object.at("checkpoint").at("order").get<std::uint32_t>() != candidate_next ||
                !overlaps(character_position_, character_height_, character_radius_, world_.at(id).translation, triggers_.at(id))) continue;
            candidate_checkpoints["respawn"] = Vector3{{world_.at(id).translation[0],
                world_.at(id).translation[1] - triggers_.at(id)[1] / 2, world_.at(id).translation[2]}};
            ++candidate_next;
            candidate_events.push_back(event(input.tick, "checkpoint.entered", object));
            if (candidate_next == checkpoint_count_ + 1) {
                candidate_completed = true;
                candidate_events.push_back(event(input.tick, "run.completed", object));
            }
            break;
        }
        if (candidate_events.size() > scene3d_max_events_per_tick) reject("SCENE3D_EVENT_BUDGET", "#/events");
        collected_ = std::move(candidate_collected);
        open_ = std::move(candidate_open);
        checkpoints_ = std::move(candidate_checkpoints);
        next_checkpoint_ = candidate_next;
        completed_ = candidate_completed;
        tick_ = input.tick;
        sequence_ = input.sequence;
        events_ = std::move(candidate_events);
        commit(input, sample);
    } catch (const std::exception&) {
        // Jolt内部状态属于本代运行，失败后禁止继续使用或发布候选领域状态。
        failed_ = true;
        throw;
    }
    return events_;
}

void Runtime::commit(const InputFrame& input, const CharacterSample& sample) {
    RenderFrame frame;
    frame.tick = input.tick;
    frame.sequence = input.sequence;
    frame.snapshot_hash = snapshot_hash_;
    frame.character_position = character_position_;
    frame.character_rotation = character_rotation_;
    frame.grounded = sample.grounded;
    frame.next_checkpoint = next_checkpoint_;
    frame.completed = completed_;
    for (const auto& [id, object] : objects_) {
        ObjectRenderState item;
        item.object_id = id;
        item.collected = collected_.at(id);
        item.open = open_.at(id);
        item.translation = world_.at(id).translation;
        item.rotation = world_.at(id).rotation;
        item.visible = object.at("kind") != "key" || !item.collected;
        frame.objects.push_back(std::move(item));
    }
    frames_.push_back(std::move(frame));
    while (frames_.size() > 2) frames_.pop_front();
}

RenderFrame Runtime::interpolated_frame(double alpha) const {
    if (!std::isfinite(alpha) || alpha < 0 || alpha > 1) reject("SCENE3D_INTERPOLATION_ALPHA", "#/alpha");
    if (frames_.size() < 2 || alpha == 1) return frames_.back();
    if (alpha == 0) return frames_.front();
    const RenderFrame& previous = frames_.front();
    const RenderFrame& current = frames_.back();
    RenderFrame result = current;
    for (std::size_t axis = 0; axis < 3; ++axis)
        result.character_position.value[axis] = previous.character_position[axis] * (1 - alpha) + current.character_position[axis] * alpha;
    return result;
}

const RenderFrame& Runtime::current_frame() const { return frames_.back(); }

Json Runtime::save_state() const {
    if (failed_) reject("SCENE3D_RUNTIME_FAILED", "#/runtime");
    Json collected = Json::array();
    Json open = Json::array();
    for (const auto& [id, value] : collected_) if (value) collected.push_back(id);
    for (const auto& [id, value] : open_) if (value) open.push_back(id);
    Json state = {{"format", "gg-scene3d-save/1"}, {"snapshotHash", snapshot_hash_},
                  {"tick", std::to_string(tick_)}, {"sequence", std::to_string(sequence_)},
                  {"nextCheckpoint", next_checkpoint_}, {"completed", completed_},
                  {"characterPosition", array3(character_position_)},
                  {"respawnPosition", array3(checkpoints_.at("respawn"))},
                  {"collected", collected}, {"openDoors", open}};
    if (state.dump().size() > scene3d_max_save_bytes) reject("SCENE3D_SAVE_BUDGET", "#/save");
    return state;
}

const std::string& Runtime::snapshot_hash() const { return snapshot_hash_; }
std::uint64_t Runtime::tick() const { return tick_; }
bool Runtime::completed() const { return completed_; }
bool Runtime::failed() const { return failed_; }
}



