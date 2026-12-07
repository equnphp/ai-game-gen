// 生成已提交 tick 的 Host 意图，所有播放证据只从同代的真实回执进入。
#include "engine/audio_voices.hpp"
#include "engine/resource.hpp"

#include <algorithm>
#include <cmath>
#include <set>
#include <tuple>

namespace gg::runtime {
namespace {
using Voice = AudioVoiceState;
constexpr std::size_t max_pending = 256;
constexpr std::size_t max_voices = 64;

bool terminal(Voice state) {
    return state == Voice::failed || state == Voice::ended || state == Voice::stopped;
}

bool live(Voice state, bool loop) {
    return !terminal(state) && !(state == Voice::blocked && !loop) && state != Voice::stop_requested;
}

void clear_position(AudioVoiceSnapshot& voice) {
    voice.position.reset();
    voice.part.clear();
    voice.position_source = "unavailable";
}

AudioSourceKey source_key(const Json& row) {
    return {text(row.at("entityId")), text(row.at("componentId"))};
}

void source_reference(const Json& component, const Json& descriptor) {
    const auto& clip = component.at("data").at("clip");
    require(clip.at("scopeDocumentId").is_null(), "AUDIO_SOURCE_BINDING_MISMATCH");
    const bool document = clip.at("kind") == "document" && clip.at("type") == "audio.clip";
    const bool legacy_asset = component.at("schemaVersion") == 1 && clip.at("kind") == "asset" &&
        clip.at("type") == "audio" && descriptor.at("clipDocumentId").is_null() &&
        clip.at("id") == descriptor.at("sourceAssetId");
    require((document && clip.at("id") == descriptor.at("clipDocumentId")) || legacy_asset,
        "AUDIO_SOURCE_BINDING_MISMATCH");
}
}

AudioVoices::AudioVoices(const Json& bundle, const AudioPcmResources& pcm, std::string epoch,
    std::string runtime, std::uint64_t generation, std::function<std::string()> new_id)
    : epoch_(std::move(epoch)), runtime_(std::move(runtime)), generation_(generation), new_id_(std::move(new_id)) {
    require(uuid(epoch_) && uuid(runtime_) && bool(new_id_), "INVALID_RUNTIME_IDENTITY");
    require(bundle.at("bundleFormat") == "gg-runtime-bundle-1.2", "BUNDLE_FORMAT_UNSUPPORTED");
    const auto& audio = bundle.at("audio");
    require(audio.at("profileId") == "gg-audio-io-1", "AUDIO_PCM_PROFILE_UNSUPPORTED");
    const auto master = text(audio.at("masterBusId"));
    for (const auto& row : audio.at("buses")) {
        const auto id = text(row.at("id"));
        const auto parent = row.at("parentId").is_null() ? std::string{} : text(row.at("parentId"));
        const auto gain = row.at("mute") == true ? 0.0 : row.at("gain").get<double>();
        const auto limit = row.at("voiceLimit").get<std::size_t>();
        const auto policy = text(row.at("stealPolicy"));
        require(!id.empty() && (id == master) == parent.empty() && std::isfinite(gain) && gain >= 0 && gain <= 4 &&
            limit > 0 && limit <= max_voices && (policy == "reject" || policy == "oldest" || policy == "quietest") &&
            buses_.emplace(id, Bus{parent,policy,gain,limit}).second, "AUDIO_MIXER_INVALID");
    }
    if (buses_.empty()) {
        require(master == "master", "AUDIO_MIXER_INVALID");
        buses_.emplace(master, Bus{"","reject",1,max_voices});
    }
    require(buses_.contains(master), "AUDIO_MIXER_INVALID");
    std::map<std::string, std::vector<std::string>> paths;
    for (const auto& [id, bus] : buses_) {
        auto& path = paths[id];
        for (auto next = id; !next.empty(); next = buses_.at(next).parent) {
            require(buses_.contains(next) && path.size() <= 16 &&
                std::ranges::find(path, next) == path.end(), "AUDIO_MIXER_INVALID");
            path.push_back(next);
        }
        require(path.back() == master, "AUDIO_MIXER_INVALID");
    }

    const auto& entities = bundle.at("scene").at("entities");
    for (const auto& row : audio.at("sources")) {
        const auto key = source_key(row);
        const auto buffer = text(row.at("bufferKey"));
        const auto bus = text(row.at("busId"));
        require(uuid(key.first) && uuid(key.second) && entities.contains(key.first) &&
            pcm.descriptors.contains(buffer) && paths.contains(bus), "AUDIO_SOURCE_BINDING_MISMATCH");
        const auto& entity = entities.at(key.first);
        const auto& components = entity.at("components");
        require(components.contains(key.second), "AUDIO_SOURCE_BINDING_MISMATCH");
        const auto& component = components.at(key.second);
        require(component.at("id") == key.second && component.at("type") == "audio.source" &&
            component.at("enabled") == true &&
            (component.at("schemaVersion") == 1 || component.at("schemaVersion") == 2),
            "AUDIO_SOURCE_BINDING_MISMATCH");
        const auto& data = component.at("data");
        const auto& descriptor = pcm.descriptors.at(buffer);
        source_reference(component, descriptor);
        require(row.at("nativeTransport").is_null(), "AUDIO_NATIVE_TRANSPORT_UNSUPPORTED");
        require(row.at("spatial") == false && data.at("spatial") == false, "AUDIO_SPATIAL_UNSUPPORTED");
        const auto& author_bus = data.at("bus");
        require(bus == (author_bus == "master" ? master : text(author_bus)) && row.at("volume") == data.at("volume") &&
            row.at("loop") == data.at("loop") && row.at("playOnStart") == data.at("playOnStart"),
            "AUDIO_SOURCE_BINDING_MISMATCH");
        auto gain = data.at("volume").get<double>();
        for (const auto& name : paths.at(bus)) gain *= buses_.at(name).gain;
        require(std::isfinite(gain) && gain >= 0 && gain <= 16 && data.at("volume").get<double>() <= 1,
            "AUDIO_GAIN_RANGE");
        std::map<std::string, std::uint64_t> frames;
        for (const auto* part : {"once", "intro", "loop"}) {
            const auto& item = descriptor.at(part);
            if (!item.is_null()) frames.emplace(part, runtime_u64(item.at("frames")));
        }
        require(sources_.emplace(key, Source{buffer, paths.at(bus), std::move(frames),
            entity.at("scheduleOrdinal").get<std::uint32_t>(), gain,
            data.at("loop").get<bool>(), data.at("playOnStart").get<bool>()}).second, "AUDIO_SOURCE_BINDING_MISMATCH");
    }
    for (const auto& [entity, row] : entities.items())
        for (const auto& [id, item] : row.at("components").items())
            if (item.at("type") == "audio.source" && item.at("enabled") == true)
                require(sources_.contains({entity,id}), "AUDIO_SOURCE_BINDING_MISMATCH");
}

bool AudioVoices::supports(const AudioSourceKey& source) const {
    return !state_.released && sources_.contains(source);
}

Json AudioVoices::packet(std::string_view method, const std::string& request, Json params) const {
    return {{"protocolVersion","1.1"}, {"epoch",epoch_}, {"runtimeId",runtime_},
        {"requestId",request}, {"method",method}, {"params",std::move(params)}};
}

void AudioVoices::request(State& state, std::vector<Json>& output, const AudioSourceKey& source,
    const std::string& voice, std::string_view operation, Json params) {
    require(state.pending.size() < max_pending, "AUDIO_REQUEST_BUDGET");
    const auto id = new_id_();
    require(uuid(id) && state.pending.emplace(id, Pending{source,voice,std::string(operation)}).second,
        "RNG_UNAVAILABLE");
    output.push_back(packet(operation,id,std::move(params)));
}

void AudioVoices::stop(State& state, const AudioSourceKey& source, std::vector<Json>& output) {
    const auto existing = state.voices.find(source);
    if (existing == state.voices.end() || !live(existing->second.state,sources_.at(source).loop)) return;
    auto& voice = existing->second;
    request(state,output,source,voice.voice_id,"audio.voice.stop",{{"voiceId",voice.voice_id},{"fadeOutMs",0}});
    voice.state = Voice::stop_requested;
    clear_position(voice);
}

AudioVoiceBatch AudioVoices::commit(std::uint64_t tick, const std::vector<AudioSourceKey>& plays) {
    require(!state_.released && !state_.paused && (!state_.tick || *state_.tick < tick), "AUDIO_TICK_INVALID");
    std::vector<AudioSourceKey> intents;
    if (!state_.tick) {
        for (const auto& [key, source] : sources_) if (source.on_start) intents.push_back(key);
        std::ranges::sort(intents, [&](const auto& a, const auto& b) {
            return std::tie(sources_.at(a).schedule_ordinal,a) < std::tie(sources_.at(b).schedule_ordinal,b);
        });
    }
    intents.insert(intents.end(), plays.begin(), plays.end());
    if (intents.empty()) {
        state_.tick = tick;
        return {};
    }
    auto next = state_;
    next.tick = tick;
    AudioVoiceBatch batch;
    std::map<AudioSourceKey,std::size_t> last;
    for (std::size_t i = 0; i < intents.size(); ++i) last[intents[i]] = i;
    for (std::size_t i = 0; i < intents.size(); ++i) {
        const auto& key = intents[i];
        if (last.at(key) != i) continue;
        const auto source = sources_.find(key);
        if (source == sources_.end()) {
            batch.diagnostics.push_back({key,"AUDIO_SOURCE_UNKNOWN"});
            continue;
        }
        const auto& config = source->second;
        const auto empty = config.frames.at("once") == 0;
        std::set<AudioSourceKey> evict;
        bool admitted = true;
        for (const auto& bus : config.bus_path) {
            if (empty) break;
            const auto& mixer = buses_.at(bus);
            std::vector<AudioSourceKey> occupied;
            for (const auto& [other, voice] : next.voices) {
                if (other == key || !live(voice.state,sources_.at(other).loop) ||
                    evict.contains(other)) continue;
                const auto& path = sources_.at(other).bus_path;
                if (std::ranges::find(path,bus) != path.end()) occupied.push_back(other);
            }
            if (occupied.size() < mixer.limit) continue;
            if (mixer.policy == "reject") { admitted = false; break; }
            const auto victim = std::ranges::min_element(occupied, [&](const auto& a, const auto& b) {
                const auto& av = next.voices.at(a);
                const auto& bv = next.voices.at(b);
                const auto ag = mixer.policy == "quietest" ? sources_.at(a).gain : 0;
                const auto bg = mixer.policy == "quietest" ? sources_.at(b).gain : 0;
                return std::tie(ag,av.start_order) < std::tie(bg,bv.start_order);
            });
            evict.insert(*victim);
        }
        if (!admitted) {
            batch.diagnostics.push_back({key,"VOICE_LIMIT"});
            continue;
        }
        for (const auto& victim : evict) stop(next,victim,batch.requests);
        stop(next,key,batch.requests);
        const auto prior = next.voices.find(key);
        const auto ordinal = prior == next.voices.end() ? 1 : prior->second.ordinal + 1;
        const auto id = new_id_();
        require(ordinal > 0 && uuid(id) && std::ranges::none_of(next.voices,
            [&](const auto& item) { return item.second.voice_id == id; }), "AUDIO_VOICE_IDENTITY");
        require(next.start_order < UINT64_MAX, "AUDIO_VOICE_IDENTITY");
        AudioVoiceSnapshot voice{id,ordinal,tick,++next.start_order,empty ? Voice::ended : Voice::accepted,
            empty ? "empty" : "", empty ? "empty" : "", std::nullopt, "", "unavailable"};
        if (!empty) request(next,batch.requests,key,id,"audio.voice.start",{{"voiceId",id},
            {"source",{{"entityId",key.first},{"componentId",key.second}}}, {"sourceOrdinal",std::to_string(ordinal)},
            {"bufferKey",config.buffer}, {"nativeTransportKey",nullptr}, {"loop",config.loop}, {"gain",config.gain},
            {"pan",0}, {"offsetFrame","0"}, {"startTick",std::to_string(tick)},
            {"unlockPolicy",config.loop ? "retry_once" : "drop"}});
        next.voices.insert_or_assign(key,std::move(voice));
    }
    state_ = std::move(next);
    return batch;
}

std::vector<Json> AudioVoices::controls(bool paused) {
    if (state_.released) return {};
    const auto needed = [&](const auto& key, const auto& voice) {
        if (!paused) return voice.state == Voice::paused;
        return voice.state == Voice::scheduled || voice.state == Voice::playing ||
            (voice.state == Voice::blocked && sources_.at(key).loop);
    };
    if (std::ranges::none_of(state_.voices, [&](const auto& item) { return needed(item.first,item.second); })) {
        state_.paused = paused;
        return {};
    }
    auto next = state_;
    std::vector<Json> output;
    next.paused = paused;
    for (auto& [key, voice] : next.voices) {
        if (!needed(key,voice)) continue;
        if (paused) {
            request(next,output,key,voice.voice_id,"audio.voice.pause",{{"voiceId",voice.voice_id}});
            voice.state = Voice::pause_requested;
            voice.evidence.clear();
        } else {
            request(next,output,key,voice.voice_id,"audio.voice.resume",{{"voiceId",voice.voice_id}});
            voice.state = Voice::resume_requested;
            voice.evidence.clear();
        }
        clear_position(voice);
    }
    state_ = std::move(next);
    return output;
}

std::vector<Json> AudioVoices::pause() { return controls(true); }
std::vector<Json> AudioVoices::resume() { return controls(false); }
std::vector<Json> AudioVoices::pump_controls() { return controls(state_.paused); }

std::vector<Json> AudioVoices::release() {
    if (state_.released) return {};
    state_.released = true;
    auto detached = std::move(state_.voices);
    std::set<std::string> ids;
    for (const auto& [id, pending] : state_.pending) ids.insert(id);
    state_.pending.clear();
    state_.unlocked = false;
    std::vector<Json> stops;
    for (const auto& [key, voice] : detached) {
        if (!live(voice.state,sources_.at(key).loop)) continue;
        const auto id = new_id_();
        require(uuid(id) && ids.insert(id).second, "RNG_UNAVAILABLE");
        stops.push_back(packet("audio.voice.stop",id,{{"voiceId",voice.voice_id},{"fadeOutMs",0}}));
    }
    return stops;
}

const AudioVoiceSnapshot* AudioVoices::current(const AudioSourceKey& source) const {
    if (state_.released) return nullptr;
    const auto it = state_.voices.find(source);
    return it == state_.voices.end() ? nullptr : &it->second;
}

std::vector<AudioVoiceSnapshot> AudioVoices::snapshot() const {
    std::vector<AudioVoiceSnapshot> voices;
    for (const auto& [key, voice] : state_.voices) {
        if (sources_.contains(key) && !terminal(voice.state)) voices.push_back(voice);
    }
    std::ranges::sort(voices, {}, [](const AudioVoiceSnapshot& voice) {
        return std::tie(voice.start_tick, voice.start_order, voice.voice_id);
    });
    return voices;
}

bool AudioVoices::reply(const Json& message) {
    const auto request_id = text(message.at("requestId"));
    const auto pending = state_.pending.find(request_id);
    if (pending == state_.pending.end() || message.at("method") != pending->second.method) return false;
    const auto current = state_.voices.find(pending->second.source);
    if (current == state_.voices.end() || current->second.voice_id != pending->second.voice) {
        state_.pending.erase(pending);
        return false;
    }
    auto fresh = current->second;
    const auto& method = pending->second.method;
    const auto expected = method == "audio.voice.start" ? Voice::accepted :
        method == "audio.voice.pause" ? Voice::pause_requested :
        method == "audio.voice.resume" ? Voice::resume_requested : Voice::stop_requested;
    if (fresh.state != expected) {
        state_.pending.erase(pending);
        return false;
    }
    if (message.at("ok") == false) {
        // 原请求已明确返回失败，不重放；控制失败仍可能留有 Host 对象，保留当前待控制状态。
        if (expected == Voice::accepted) fresh.state = Voice::failed;
        fresh.reason = text(message.at("error").at("code"));
        fresh.evidence = "error";
    } else {
        const auto& data = message.at("data");
        require(data.at("voiceId") == fresh.voice_id, "AUDIO_VOICE_RECEIPT_MISMATCH");
        const auto& state = data.at("state");
        fresh.reason.clear();
        fresh.evidence.clear();
        clear_position(fresh);
        if (expected == Voice::accepted) {
            const auto evidence = text(data.at("evidence"));
            require(data.at("backend") == "webaudio_f32", "AUDIO_BACKEND_MISMATCH");
            require((state == "scheduled" && evidence == "web_audio_scheduled") ||
                (state == "blocked" && evidence == "gesture_required"), "AUDIO_VOICE_EVIDENCE_MISMATCH");
            fresh.state = state == "scheduled" ? Voice::scheduled : Voice::blocked;
            fresh.evidence = evidence;
        } else if (expected == Voice::resume_requested) {
            require(state == "scheduled" || state == "blocked", "AUDIO_VOICE_EVIDENCE_MISMATCH");
            fresh.state = state == "scheduled" ? Voice::scheduled : Voice::blocked;
            fresh.evidence = state == "scheduled" ? "web_audio_scheduled" : "gesture_required";
        } else if (expected == Voice::pause_requested) {
            require(state == "paused" || state == "pause_requested", "AUDIO_VOICE_EVIDENCE_MISMATCH");
            if (state == "paused") fresh.state = Voice::paused;
        } else {
            require(state == "stopped" || state == "stop_requested", "AUDIO_VOICE_EVIDENCE_MISMATCH");
            if (state == "stopped") fresh.state = Voice::stopped;
        }
    }
    current->second = std::move(fresh);
    state_.pending.erase(pending);
    return true;
}

bool AudioVoices::event(const Json& message) {
    const auto sequence = runtime_u64(message.at("eventSeq"));
    if (state_.event_sequence && *state_.event_sequence >= sequence) return false;
    const auto& data = message.at("data");
    if (message.at("event") == "audio.unlocked") {
        require(data.at("backend") == "webaudio_f32" && data.at("evidence") == "audio_context_running",
            "AUDIO_VOICE_EVIDENCE_MISMATCH");
        state_.event_sequence = sequence;
        state_.unlocked = true;
        return true;
    }
    if (message.at("event") != "audio.voice_observed") return false;
    const auto id = text(data.at("voiceId"));
    const auto ordinal = runtime_u64(data.at("sourceOrdinal"));
    const auto found = std::ranges::find_if(state_.voices,[&](const auto& item) {
        return item.second.voice_id == id && item.second.ordinal == ordinal;
    });
    if (found == state_.voices.end() || terminal(found->second.state)) {
        state_.event_sequence = sequence;
        return false;
    }
    const auto& config = sources_.at(found->first);
    auto fresh = found->second;
    const auto& status = data.at("state");
    const auto evidence = text(data.at("evidence"));
    const auto ignore_late = [&] { state_.event_sequence = sequence; return false; };
    if (status == "scheduled") {
        require(evidence == "web_audio_scheduled", "AUDIO_VOICE_EVIDENCE_MISMATCH");
        if (!(fresh.state == Voice::accepted || fresh.state == Voice::resume_requested ||
            fresh.state == Voice::scheduled || (fresh.state == Voice::blocked && config.loop && !state_.paused)))
            return ignore_late();
        fresh.state = Voice::scheduled;
    } else if (status == "ended") {
        require(evidence == "web_audio_onended", "AUDIO_VOICE_EVIDENCE_MISMATCH");
        if (config.loop || fresh.state != Voice::scheduled) return ignore_late();
        fresh.state = Voice::ended;
    } else if (status == "blocked" || status == "paused") {
        require(evidence == "context_suspended", "AUDIO_VOICE_EVIDENCE_MISMATCH");
        if (fresh.state == Voice::stop_requested || fresh.state == Voice::paused ||
            (fresh.state == Voice::pause_requested && status != "paused") ||
            (status == "paused" && fresh.state != Voice::pause_requested)) return ignore_late();
        fresh.state = status == "blocked" ? Voice::blocked : Voice::paused;
    } else if (status == "stopped") {
        // WebAudio 停止确认由该 stop 的配对回复表达，无 native_on_stop 事件证据。
        return ignore_late();
    } else if (status == "failed") {
        require(evidence == "error", "AUDIO_VOICE_EVIDENCE_MISMATCH");
        fresh.state = Voice::failed;
    } else {
        // 当前协商只允许 WebAudio 的 scheduled/onended，native_on_play 永远不能冒充 WebAudio 播放。
        throw Error("AUDIO_VOICE_EVIDENCE_MISMATCH");
    }
    clear_position(fresh);
    fresh.position_source = text(data.at("positionSource"));
    if (data.at("positionFrame").is_null()) {
        require(data.at("part").is_null() && fresh.position_source == "unavailable",
            "AUDIO_VOICE_POSITION_MISMATCH");
    } else {
        fresh.part = text(data.at("part"));
        fresh.position = runtime_u64(data.at("positionFrame"));
        require((fresh.position_source == "backend" || fresh.position_source == "scheduled_estimate") &&
            config.frames.contains(fresh.part) && *fresh.position <= config.frames.at(fresh.part),
            "AUDIO_VOICE_POSITION_MISMATCH");
    }
    fresh.evidence = evidence;
    fresh.reason = text(data.at("reasonCode"));
    found->second = std::move(fresh);
    state_.event_sequence = sequence;
    return true;
}

bool AudioVoices::complete(std::uint64_t generation, const Json& message) {
    if (state_.released || generation != generation_ || !message.is_object() ||
        message.value("epoch","") != epoch_ || message.value("runtimeId","") != runtime_ ||
        message.value("protocolVersion","") != "1.1") return false;
    return message.contains("event") ? event(message) : reply(message);
}
}
