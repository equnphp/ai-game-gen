// 这些基本用例以确切的 Host IO 回执驱动状态机，无平台播放依赖。
#include "engine/audio_voices.hpp"

#include <iostream>

namespace {
using namespace gg;
using namespace gg::runtime;
using Voice = AudioVoiceState;

std::string id(unsigned value) {
    const auto tail = std::to_string(value);
    return "00000000-0000-4000-8000-" + std::string(12-tail.size(),'0') + tail;
}

struct Fixture {
    const std::string epoch = id(1), runtime = id(2), clip = id(3), buffer = hash("fixture PCM");
    const AudioSourceKey source{id(4),id(5)}, other{id(6),id(7)};
    unsigned sequence = 100;
    Json bundle;
    AudioPcmResources pcm;
    explicit Fixture(bool empty = false, bool loop = false) {
        pcm.descriptors.emplace(buffer, Json{{"clipDocumentId",clip},
            {"once",{{"frames",empty ? "0" : "8"}}},{"intro",nullptr},{"loop",nullptr}});
        bundle = {{"bundleFormat","gg-runtime-bundle-1.2"}, {"scene",{{"entities",Json::object()}}},
            {"audio",{{"profileId","gg-audio-io-1"},{"sources",Json::array()},
            {"buses",Json::array()},{"masterBusId","master"}}}};
        add(source,1,true,loop,1.0);
    }
    void add(const AudioSourceKey& key, unsigned order, bool on_start, bool loop, double volume) {
        Json data{{"clip",{{"kind","document"},{"type","audio.clip"},{"id",clip},{"scopeDocumentId",nullptr}}},
            {"bus","master"},{"volume",volume},{"loop",loop},{"playOnStart",on_start},{"spatial",false}};
        bundle["scene"]["entities"][key.first] = {{"scheduleOrdinal",order},{"components",
            {{key.second,{{"id",key.second},{"type","audio.source"},{"enabled",true},{"schemaVersion",2},{"data",data}}}}}};
        bundle["audio"]["sources"].push_back({{"entityId",key.first},{"componentId",key.second},
            {"bufferKey",buffer},{"nativeTransport",nullptr},{"busId","master"},
            {"volume",volume},{"loop",loop},{"playOnStart",on_start},{"spatial",false}});
    }
    AudioVoices voices() {
        return AudioVoices(bundle,pcm,epoch,runtime,9,[this]{return id(++sequence);});
    }
    Json reply(const Json& request, Json data) const {
        data["voiceId"] = request.at("params").at("voiceId");
        return {{"protocolVersion","1.1"},{"epoch",epoch},{"runtimeId",runtime},
            {"requestId",request.at("requestId")},{"method",request.at("method")},{"ok",true},{"data",data}};
    }
    Json scheduled(const Json& request) const {
        return reply(request,{{"state","scheduled"},{"backend","webaudio_f32"},{"evidence","web_audio_scheduled"}});
    }
    Json observed(const Json& start, unsigned seq, const char* state, const char* evidence) const {
        return {{"protocolVersion","1.1"},{"epoch",epoch},{"runtimeId",runtime},{"eventSeq",std::to_string(seq)},
            {"event","audio.voice_observed"},{"observedAtMonotonicMs",20},
            {"data",{{"voiceId",start.at("params").at("voiceId")},
                {"sourceOrdinal",start.at("params").at("sourceOrdinal")},{"state",state},{"evidence",evidence},
                {"reasonCode","fixture"},{"positionFrame",nullptr},{"positionSource","unavailable"},{"part",nullptr}}}};
    }
};

void lifecycle() {
    Fixture fixture;
    auto voices = fixture.voices();
    const auto first = voices.commit(5,{}).requests.at(0);
    require(first.at("method") == "audio.voice.start" && first.at("params").at("startTick") == "5" &&
        voices.current(fixture.source)->state == Voice::accepted && !voices.current(fixture.source)->position,
        "AUDIO_TEST_ACCEPTED");
    require(!voices.complete(8,fixture.scheduled(first)) && voices.complete(9,fixture.scheduled(first)) &&
        voices.current(fixture.source)->state == Voice::scheduled &&
        !voices.complete(9,fixture.scheduled(first)), "AUDIO_TEST_RECEIPT");
    auto pause = voices.pause().at(0);
    require(voices.current(fixture.source)->state == Voice::pause_requested && voices.resume().empty(),
        "AUDIO_TEST_PAUSE_PENDING");
    require(voices.complete(9,fixture.reply(pause,{{"state","paused"}})), "AUDIO_TEST_PAUSE_FACT");
    auto resume = voices.pump_controls().at(0);
    require(resume.at("method") == "audio.voice.resume" &&
        voices.complete(9,fixture.reply(resume,{{"state","scheduled"}})) &&
        voices.current(fixture.source)->state == Voice::scheduled, "AUDIO_TEST_RESUME");
    const auto repeat = voices.commit(6,{fixture.source,fixture.source}).requests;
    require(repeat.size() == 2 && repeat[0].at("method") == "audio.voice.stop" &&
        repeat[0].at("params").at("fadeOutMs") == 0 && repeat[1].at("method") == "audio.voice.start" &&
        repeat[1].at("params").at("sourceOrdinal") == "2", "AUDIO_TEST_RESTART");
    const auto next = repeat[1];
    require(voices.complete(9,fixture.scheduled(next)) &&
        !voices.complete(9,fixture.observed(first,1,"ended","web_audio_onended")) &&
        voices.current(fixture.source)->state == Voice::scheduled, "AUDIO_TEST_OLD_VOICE");
    require(voices.complete(9,fixture.observed(next,2,"ended","web_audio_onended")) &&
        voices.current(fixture.source)->state == Voice::ended, "AUDIO_TEST_NATURAL_END");
    require(voices.commit(7,{}).requests.empty(), "AUDIO_TEST_ONLY_FIRST_TICK");
    require(voices.commit(8,{fixture.source}).requests.size() == 1 &&
        voices.release().size() == 1 && voices.release().empty() &&
        !voices.complete(9,fixture.observed(next,3,"ended","web_audio_onended")) &&
        voices.current(fixture.source) == nullptr, "AUDIO_TEST_GENERATION_RELEASE");
}

void limits() {
    Fixture empty(true);
    auto no_voice = empty.voices();
    require(no_voice.commit(0,{}).requests.empty() &&
        no_voice.current(empty.source)->state == Voice::ended, "AUDIO_TEST_EMPTY_FINISHED");
    Fixture fixture;
    fixture.add(fixture.other,2,false,false,0.5);
    fixture.bundle["audio"]["buses"] = Json::array({{{"id","master"},{"parentId",nullptr},
        {"gain",0.75},{"mute",false},{"voiceLimit",1},{"stealPolicy","reject"}}});
    auto voices = fixture.voices();
    const auto start = voices.commit(1,{}).requests.at(0);
    require(start.at("params").at("gain") == 0.75 && voices.commit(2,{fixture.other}).diagnostics.at(0).code ==
        "VOICE_LIMIT", "AUDIO_TEST_MIXER");
    auto forged = fixture.reply(start,{{"state","playing"},{"backend","webaudio_f32"},{"evidence","native_on_play"}});
    bool refused = false;
    try { (void)voices.complete(9,forged); }
    catch (const Error& error) { refused = error.code == "AUDIO_VOICE_EVIDENCE_MISMATCH"; }
    require(refused && voices.current(fixture.source)->state == Voice::accepted &&
        voices.complete(9,fixture.scheduled(start)), "AUDIO_TEST_UNPROVEN_PLAYING");
}
}

int main() {
    try {
        lifecycle();
        limits();
        std::cout << "audio-voices basic cases passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
