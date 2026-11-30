// 数据边严格类型化，exec与data分别禁止自由环；未连完的作者草稿不冒充可编译产物。
#include "engine/graph.hpp"
#include "engine/catalog.hpp"
#include "contracts.hpp"
#include <algorithm>
#include <deque>

namespace gg::compiler {
const Json& node_catalog() {return contracts::graph_nodes();}
std::string node_catalog_hash() {return contracts::graph_nodes_hash();}
namespace {
const Json& description(const std::string& type,bool graph2) {
    const auto& catalog=graph2?contracts::graph2_nodes():node_catalog();
    for(const auto& node:catalog.at("nodes"))if(node.at("id")==type)return node;
    throw Error(graph2?"CAPABILITY_NOT_IMPLEMENTED":"UNSUPPORTED_NODE");
}
std::string parameter_type(const Json& value) {
    static const std::set<std::string> types{"bool","i32","f64","string","vec2","entity","asset","document","subobject"};
    require(value.is_object() && value.size()==2 && value.contains("type") && value.contains("value"),"TYPE_MISMATCH");
    const auto type=text(value.at("type"));require(types.contains(type),"TYPE_MISMATCH");return type;
}
std::string node_generic(const GraphSource& graph,const Json& node) {
    const auto type=text(node.at("type"));const auto& parameters=node.at("parameters");
    if (type=="value.constant") return parameter_type(parameters.at("value"));
    if (type=="math.add") {
        const auto& value=parameters.at("valueType");require(parameter_type(value)=="string","TYPE_MISMATCH");
        const auto concrete=text(value.at("value"));require(concrete=="i32" || concrete=="f64" || concrete=="vec2","TYPE_MISMATCH");return concrete;
    }
    if(type=="variable.read" || type=="variable.write") {
        const auto& parameter=parameters.at("variableId");require(parameter_type(parameter)=="subobject" && !parameter.at("value").is_null(),"TYPE_MISMATCH");
        const auto& reference=parameter.at("value");
        require(reference.at("kind")=="subobject" && reference.at("type")=="graph.variable" && reference.at("scopeDocumentId")==graph.document_id,"INVALID_REFERENCE");
        const auto id=text(reference.at("id"));require(graph.body.at("variables").contains(id),"INVALID_REFERENCE");
        const auto& variable=graph.body.at("variables").at(id);
        if(type=="variable.write") require(variable.at("mutable").get<bool>(),"IMMUTABLE_VARIABLE");
        return parameter_type(variable.at("value"));
    }
    return "";
}
void check_parameters(const GraphSource& graph,const Json& node,const Json& definition) {
    const auto& parameters=node.at("parameters");const auto& expected=definition.at("parameters");
    require(parameters.size()==expected.size(),"INVALID_PARAMETER");
    for(auto item=expected.begin();item!=expected.end();++item) {
        require(parameters.contains(item.key()),"INVALID_PARAMETER");
        const auto type=parameter_type(parameters.at(item.key()));const auto rule=text(item.value());
        if(rule=="T" || rule.starts_with("enum(")) continue;
        if(rule.starts_with("subobject/")) {
            require(type=="subobject","TYPE_MISMATCH");const auto& reference=parameters.at(item.key()).at("value");
            require(reference.is_object() && reference.at("kind")=="subobject" && reference.at("type")==rule.substr(10),"INVALID_REFERENCE");
        } else if(rule.starts_with("i32[")) {
            require(type=="i32","TYPE_MISMATCH");const auto ticks=parameters.at(item.key()).at("value").get<std::int64_t>();
            require(ticks>=1 && ticks<=3600000,"LIMIT_EXCEEDED");
        } else require(type==rule,"TYPE_MISMATCH");
        if(item.key()=="action" || item.key()=="name") {
            const auto value=text(parameters.at(item.key()).at("value"));require(!value.empty() && value.size()<=320,"LIMIT_EXCEEDED");
            if(item.key()=="action")require(uuid(value),"INVALID_ACTION_ID");
        }
    }
}
void acyclic(const std::map<std::string,NodePorts>& nodes,const std::map<std::string,std::vector<std::string>>& adjacent) {
    std::map<std::string,std::size_t> incoming;
    for(const auto& [id,node]:nodes) incoming[id]=0;
    for(const auto& [id,targets]:adjacent) for(const auto& target:targets) ++incoming.at(target);
    std::deque<std::string> queue;
    for(const auto& [id,count]:incoming) if(count==0)queue.push_back(id);
    std::size_t visited=0;
    while(!queue.empty()) {
        const auto id=queue.front();queue.pop_front();++visited;
        if(adjacent.contains(id))for(const auto& target:adjacent.at(id))if(--incoming.at(target)==0)queue.push_back(target);
    }
    require(visited==nodes.size(),"DEPENDENCY_CYCLE");
}
void check_author_node(const Json& body,const Json& node,const Json& definition) {
    const auto& type=node.at("type");
    const auto& effect=definition.at("effect");
    // 此版登记的七个纯值节点可跨域，编辑器另可用本图变量及分支/顺序控制。
    if(body.at("graphType")=="formula")require(effect=="pure","UNSUPPORTED_CAPABILITY");
    else if(body.at("executionDomain")=="editor_local")
        require(effect=="pure" || type=="variable.read" || type=="variable.write" ||
                type=="flow.branch" || type=="flow.sequence","UNSUPPORTED_CAPABILITY");
    else if(body.at("graphType")=="subgraph")require(effect!="event","UNSUPPORTED_CAPABILITY");
    const auto& params=node.at("parameters");
    if(type=="value.constant") {
        // 目录的此参数引用原九种值定义，完整作者文档已验证值的形状。
        require(params.size()==1 && params.contains("value"),"INVALID_PARAMETER");
        (void)parameter_type(params.at("value"));
    } else schema_check(params,definition.at("parameterSchema"));
}
}
GraphAnalysis analyze_graph(const GraphSource& graph,bool complete) {
    require(graph.schema==1 || graph.schema==2,"UNSUPPORTED_GRAPH_SCHEMA");
    const bool graph2=graph.schema==2;
    static const auto schemas=parse(document_schema_v2,1048576);
    const Json document={{"kind","graph"},{"schemaVersion",graph.schema},{"body",graph.body}};
    if(graph2) {
        // 先区分合法作者格式和本编译器能执行的子集，集合不能被裁剪成基础值。
        static const auto author_schema=parse(graph2_author_json,1048576);
        schema_check(document,author_schema);
    }
    if(graph2 && complete) {
        const auto& signature=graph.body.at("signature");
        require(graph.body.at("graphType")=="behavior" && graph.body.at("executionDomain")=="game_client" &&
            signature.at("interfaceVersion")==1 && signature.at("inputs").empty() && signature.at("outputs").empty(),
            "CAPABILITY_NOT_IMPLEMENTED");
        auto check_scalar=[](const Json& typed){
            const auto& type=typed.at("type");
            require(type!="list" && type!="map" && type!="record","CAPABILITY_NOT_IMPLEMENTED");
        };
        for(const auto& variable:graph.body.at("variables"))check_scalar(variable.at("value"));
        for(const auto& node:graph.body.at("nodes")) {
            (void)description(text(node.at("type")),true);
            for(const auto& parameter:node.at("parameters"))check_scalar(parameter);
        }
    }
    if(graph2 && complete)schema_check(document,contracts::graph2_compile_schema());
    if(!graph2)schema_check(document,schemas);
    if(graph2) {
        const auto& kind=graph.body.at("graphType");
        const auto& domain=graph.body.at("executionDomain");
        require((kind!="behavior" || domain=="game_client") && (kind!="workflow" || domain=="editor_local"),"UNSUPPORTED_CAPABILITY");
    }
    GraphAnalysis result;
    for(auto node=graph.body.at("nodes").begin();node!=graph.body.at("nodes").end();++node) {
        const auto& definition=description(text(node.value().at("type")),graph2);
        require(node.value().at("typeVersion")==definition.at("version"),"UNSUPPORTED_NODE_VERSION");
        const auto& supported=definition.at("supportedGraphSchemas");
        require(std::find(supported.begin(),supported.end(),Json(graph.schema))!=supported.end(),"UNSUPPORTED_GRAPH_SCHEMA");
        // Graph2 的每种节点参数均已按封闭 Schema 核验，泛型再按变量声明具体化。
        if(graph2)check_author_node(graph.body,node.value(),definition);
        else check_parameters(graph,node.value(),definition);
        const auto generic=node_generic(graph,node.value());NodePorts ports;ports.effect=text(definition.at("effect"));
        if(graph2) {
            const auto& caps=definition.at("requiredCapabilities");
            if(std::find(caps.begin(),caps.end(),Json("scene.transform.v1"))!=caps.end())
                ports.transform_opcode=text(definition.at("operations").at(0));
        }
        if(graph.body.at("graphType")=="formula")require(ports.effect=="pure","UNSUPPORTED_CAPABILITY");
        for(const auto* direction:{"inputs","outputs"}) {
            auto& output=std::string_view(direction)=="inputs"?ports.inputs:ports.outputs;
            for(auto port=definition.at(direction).begin();port!=definition.at(direction).end();++port) {
                const auto& type=graph2?port.value().at("type"):port.value();
                output[port.key()]=type=="T"?generic:text(type);
            }
        }
        result.nodes.emplace(node.key(),std::move(ports));
    }
    std::map<std::string,std::vector<std::string>> data,exec;
    for(const auto& edge:graph.body.at("edges")) {
        const auto from=text(edge.at("from").at("node")),to=text(edge.at("to").at("node"));
        const auto from_port=text(edge.at("from").at("port")),to_port=text(edge.at("to").at("port"));
        require(result.nodes.contains(from) && result.nodes.contains(to),"INVALID_REFERENCE");
        const auto& producer=result.nodes.at(from);const auto& consumer=result.nodes.at(to);
        require(producer.outputs.contains(from_port) && consumer.inputs.contains(to_port),"INVALID_PORT");
        const auto type=producer.outputs.at(from_port);require(type==consumer.inputs.at(to_port),"TYPE_MISMATCH");
        const auto executable=edge.at("kind")=="exec";require(executable==(type=="exec"),"TYPE_MISMATCH");
        if(executable) {
            require(result.exec_outputs.emplace(std::pair{from,from_port},Connection{to,to_port}).second,"DUPLICATE_CONNECTION");
            exec[from].push_back(to);
        } else {
            require(result.data_inputs.emplace(std::pair{to,to_port},Connection{from,from_port}).second,"DUPLICATE_CONNECTION");
            data[from].push_back(to);
        }
    }
    acyclic(result.nodes,data);acyclic(result.nodes,exec);
    static const std::map<std::string,std::string> events{{"event.start","onStart"},{"event.tick","onTick"},
        {"event.input","onInput"},{"event.signal","onSignal"},{"event.interval","onInterval"}};
    std::set<std::string> roots;
    for(auto entry=graph.body.at("entries").begin();entry!=graph.body.at("entries").end();++entry) if(!entry.value().is_null()) {
        const auto id=text(entry.value());require(result.nodes.contains(id),"INVALID_REFERENCE");
        const auto event=events.find(text(graph.body.at("nodes").at(id).at("type")));
        require(event!=events.end() && roots.insert(id).second,"INVALID_ENTRY");
        require(graph2 || (event->second==entry.key() && event->second!="onInterval"),"INVALID_ENTRY");
        result.entries.push_back({event->second,id});
    }
    // 新版标签只用于创作，同种事件可多次登记，入口身份和产物顺序由节点 UUID 决定。
    if(graph2)std::sort(result.entries.begin(),result.entries.end(),[](const auto& a,const auto& b){return a.node<b.node;});
    if(complete) {
        require(graph.body.at("graphType")=="behavior" && !result.entries.empty(),"UNSUPPORTED_CAPABILITY");
        for(const auto& [id,node]:result.nodes) for(const auto& [port,type]:node.inputs)
            if(type!="exec")require(result.data_inputs.contains({id,port}),"MISSING_INPUT");
        std::set<std::string> reachable=roots;std::deque<std::string> queue(roots.begin(),roots.end());
        while(!queue.empty()) {
            const auto id=queue.front();queue.pop_front();
            for(const auto& [key,target]:result.exec_outputs) if(key.first==id && reachable.insert(target.node).second)queue.push_back(target.node);
            for(const auto& [key,source]:result.data_inputs) if(key.first==id && reachable.insert(source.node).second)queue.push_back(source.node);
        }
        require(reachable.size()==result.nodes.size(),"UNREACHABLE_NODE");
        for(const auto& [id,node]:result.nodes)if(node.effect=="event")require(roots.contains(id),"INVALID_ENTRY");
    }
    return result;
}
}
