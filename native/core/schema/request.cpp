// 作者Core消息校验不进入游戏Runtime；共享值库只保留值/Schema/摘要的受管能力。
#include "core/schema/value.hpp"
#include "contracts.hpp"
namespace gg {
void request_check(const Json& request) {
    static const Json legacy=parse(message_schema,1048576);
    static const Json current=parse(message_schema_v1_1,1048576);
    const bool v11=request.is_object() && request.contains("protocolVersion") && request.at("protocolVersion")=="1.1";
    if(v11 && request.contains("op") && request.at("op")=="core.capabilities" &&
       request.contains("params") && request.at("params").contains("includeNodeCatalogs")) {
        static const auto discovery=parse(capabilities_st01_request);
        schema_check(request,discovery);
        return;
    }
    schema_check(request,v11?current:legacy);
}
}
