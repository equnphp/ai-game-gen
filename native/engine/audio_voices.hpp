// 每个运行代拥有自己的逻辑音源、回执相关性和已提交播放请求。外层只在安全 pump 阶段送包。
#pragma once
#include "engine/audio_pcm.hpp"

#include <optional>
#include <utility>

namespace gg::runtime {
using AudioSourceKey = std::pair<std::string, std::string>; // entityId、componentId

enum class AudioVoiceState {
    // accepted 表示逻辑层接受该意图；仅匹配的 Host 回执能推进其观测状态。
    accepted, scheduled, playing, blocked, pause_requested, paused, resume_requested,
    stop_requested, stopped, ended, failed
};

struct AudioVoiceSnapshot {
    std::string voice_id;
    std::uint64_t ordinal, start_tick, start_order;
    AudioVoiceState state;
    std::string evidence, reason;
    std::optional<std::uint64_t> position;
    std::string part, position_source;
};

struct AudioVoiceDiagnostic { AudioSourceKey source; std::string code; };
struct AudioVoiceBatch { std::vector<Json> requests; std::vector<AudioVoiceDiagnostic> diagnostics; };

class AudioVoices {
    struct Bus {
        std::string parent, policy;
        double gain;
        std::size_t limit;
    };
    struct Source {
        std::string buffer;
        std::vector<std::string> bus_path;
        std::map<std::string, std::uint64_t> frames;
        std::uint32_t schedule_ordinal;
        double gain;
        bool loop, on_start;
    };
    struct Pending { AudioSourceKey source; std::string voice, method; };
    struct State {
        std::map<AudioSourceKey, AudioVoiceSnapshot> voices;
        std::map<std::string, Pending> pending;
        std::optional<std::uint64_t> tick, event_sequence;
        std::uint64_t start_order = 0;
        bool paused = false, released = false, unlocked = false;
    };
    std::map<std::string, Bus> buses_;
    std::map<AudioSourceKey, Source> sources_;
    std::string epoch_, runtime_;
    std::uint64_t generation_;
    std::function<std::string()> new_id_;
    State state_;

    Json packet(std::string_view method, const std::string& request, Json params) const;
    void request(State& state, std::vector<Json>& output, const AudioSourceKey& source,
        const std::string& voice, std::string_view operation, Json params);
    void stop(State& state, const AudioSourceKey& source, std::vector<Json>& output);
    std::vector<Json> controls(bool paused);
    bool reply(const Json& message);
    bool event(const Json& message);

public:
    AudioVoices(const Json& bundle, const AudioPcmResources& pcm, std::string epoch, std::string runtime,
        std::uint64_t generation, std::function<std::string()> new_id);
    bool supports(const AudioSourceKey& source) const;
    // 只允许成功提交且未曾处理的固定步，同步产出请求但绝不调用 Host。
    AudioVoiceBatch commit(std::uint64_t tick, const std::vector<AudioSourceKey>& plays);
    std::vector<Json> pause();
    std::vector<Json> resume();
    std::vector<Json> pump_controls();
    // 屏蔽所有旧回执并返回零淡出停止请求。外层最终负责 host.runtime.release、含未知效果的清理。
    std::vector<Json> release();
    // 必须先由外层按方法完成 Host IO 消息 schema 校验并提供实际投递代次。
    bool complete(std::uint64_t generation, const Json& message);
    const AudioVoiceSnapshot* current(const AudioSourceKey& source) const;
    // 开发读口使用的全部逻辑音源快照，按开始 tick、开始顺序、voiceId 排序。
    std::vector<AudioVoiceSnapshot> snapshot() const;
    bool unlocked() const { return state_.unlocked; }
};
}
