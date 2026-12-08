// 固定MbedTLS CTR_DRBG通过标准getentropy取得熵，宿主负责同步安全熵facade。
#include "game/identity.hpp"
#include "game-build.hpp"
#include "core/schema/value.hpp"
#include <mbedtls/ctr_drbg.h>
#include <array>
#include <algorithm>
#if defined(_WIN32)
// Windows 原生回归没有 getentropy：用系统 CSPRNG 提供同样的同步熵源；Emscripten 仍走 unistd 的 getentropy。
#include <windows.h>
#include <bcrypt.h>
static int getentropy(unsigned char* output, std::size_t bytes) {
    return BCryptGenRandom(nullptr, output, static_cast<ULONG>(bytes), BCRYPT_USE_SYSTEM_PREFERRED_RNG) == 0 ? 0 : -1;
}
#else
#include <unistd.h>
#endif
namespace gg::game {
// 新档判别只看编入的 profileId；hash/runtimeBuild 由同一预像在 configure 时算出，
// 预像不含自身或输出摘要，因此这里没有可校验的循环依赖。
bool webaudio_pcm() {return std::string_view(profile_id)=="gg-wasm32-graph1-webaudio-pcm-dev-1";}
bool apk_main_touch() {return std::string_view(profile_id)=="gg-wasm32-apk-main-touch-dev-1";}
namespace {
int entropy(void*,unsigned char* output,std::size_t bytes) {
    while(bytes) {const auto count=std::min<std::size_t>(bytes,256);if(getentropy(output,count)!=0)return MBEDTLS_ERR_CTR_DRBG_ENTROPY_SOURCE_FAILED;output+=count;bytes-=count;}
    return 0;
}
struct Identity {
    mbedtls_ctr_drbg_context state;
    Identity() {
        mbedtls_ctr_drbg_init(&state);constexpr char personalization[]="GameGen ABI1.1 identity";
        const auto status=mbedtls_ctr_drbg_seed(&state,entropy,nullptr,reinterpret_cast<const unsigned char*>(personalization),sizeof(personalization)-1);
        if(status!=0){mbedtls_ctr_drbg_free(&state);throw Error("ENTROPY_UNAVAILABLE");}
        mbedtls_ctr_drbg_set_reseed_interval(&state,1024);
    }
    ~Identity(){mbedtls_ctr_drbg_free(&state);}
};
}
std::string identity_uuid() {
    static Identity identity;std::array<unsigned char,16> data{};
    require(mbedtls_ctr_drbg_random(&identity.state,data.data(),data.size())==0,"ENTROPY_UNAVAILABLE");
    data[6]=(data[6]&15)|64;data[8]=(data[8]&63)|128;constexpr char hex[]="0123456789abcdef";
    std::string result;result.reserve(36);
    for(std::size_t i=0;i<data.size();++i){if(i==4 || i==6 || i==8 || i==10)result.push_back('-');result.push_back(hex[data[i]>>4]);result.push_back(hex[data[i]&15]);}
    return result;
}
}
