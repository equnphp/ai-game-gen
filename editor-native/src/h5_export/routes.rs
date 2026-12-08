//! H5 安装档只用于本机作业，配置文档仍使用原来的 h5-v1。
use super::{Result, digest_json, hash_text, uuid_text};
use crate::{
    core_host::{CoreHost, h5_bridge::Bridge},
    h5_install::{Installation, PUBLIC_E, RULESET, WEBAUDIO_RULESET, hash},
    request,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Base,
    WebAudio,
}

impl Route {
    pub(super) const ALL: [Self; 2] = [Self::Base, Self::WebAudio];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Base => "gg-h5-graph1-source-2a.dev.1",
            Self::WebAudio => "gg-h5-graph1-webaudio-pcm.dev.1",
        }
    }

    pub(crate) fn ruleset(self) -> &'static str {
        match self {
            Self::Base => RULESET,
            Self::WebAudio => WEBAUDIO_RULESET,
        }
    }

    fn profile(self) -> &'static str {
        match self {
            Self::Base => "gg-wasm32-scalar-js-eh-2a",
            Self::WebAudio => "gg-wasm32-graph1-webaudio-pcm-dev-1",
        }
    }

    pub(crate) fn from_ruleset(ruleset: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|route| route.ruleset() == ruleset)
            .ok_or_else(|| "H5_ROUTE_UNKNOWN".into())
    }

    pub(super) fn load(self, host: &CoreHost) -> Result<Installation> {
        let installation = match self {
            Self::Base => Installation::load(host)?,
            Self::WebAudio => Installation::load_webaudio(host)?,
        };
        let module = installation.binding["compilerModule"]["sha256"]
            .as_str()
            .ok_or("H5_INSTALLATION_INVALID")?;
        Bridge::check_route(host, module, self == Self::WebAudio).map_err(|error| {
            match error.as_str() {
                "PROFILE_UNAVAILABLE" | "H5_ROUTE_UNAVAILABLE" => "H5_ROUTE_UNAVAILABLE",
                _ => "H5_INSTALLATION_INVALID",
            }
            .to_owned()
        })?;
        Ok(installation)
    }

    pub(super) fn capability(self, host: &CoreHost, scope: &Scope) -> Result<Value> {
        let (status, reason, selection_hash) = match self.load(host) {
            Ok(installation) if scope.registry == PUBLIC_E => (
                "available",
                None,
                Some(scope.selection_hash(self, &installation)?),
            ),
            Ok(_) => ("not_wired", Some("H5_ROUTE_UNAVAILABLE"), None),
            Err(error) => match error.as_str() {
                "H5_COMPONENT_REQUIRED" => ("missing", Some("H5_COMPONENT_REQUIRED"), None),
                "H5_ROUTE_HOST_UNSUPPORTED" => {
                    ("unsupported_host", Some("H5_ROUTE_HOST_UNSUPPORTED"), None)
                }
                "H5_ROUTE_UNAVAILABLE" | "PROFILE_UNAVAILABLE" => {
                    ("not_wired", Some("H5_ROUTE_UNAVAILABLE"), None)
                }
                _ => ("invalid", Some("H5_INSTALLATION_INVALID"), None),
            },
        };
        Ok(
            json!({"routeId":self.id(),"targetRulesetHash":self.ruleset(),"runtimeProfileId":self.profile(),
            "status":status,"reasonCode":reason,"selectionHash":selection_hash}),
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Selection {
    pub(crate) route_id: String,
    pub(crate) selection_hash: String,
}

impl Selection {
    pub(crate) fn route(&self) -> Result<Route> {
        if !hash_text(&json!(self.selection_hash)) {
            return Err("INVALID_MESSAGE".into());
        }
        Route::ALL
            .into_iter()
            .find(|route| route.id() == self.route_id)
            .ok_or_else(|| "H5_ROUTE_UNKNOWN".into())
    }
}

pub(super) struct Scope {
    value: Value,
    registry: Value,
    pub(super) version_id: String,
    pub(super) entry_scene_id: String,
}

impl Scope {
    pub(super) fn read(
        host: &mut CoreHost,
        project: &str,
        branch: &str,
        revision: &str,
        config: &str,
    ) -> Result<Self> {
        if ![project, branch, config].into_iter().all(uuid_text)
            || !revision
                .parse::<u64>()
                .is_ok_and(|v| v.to_string() == revision)
        {
            return Err("INVALID_MESSAGE".into());
        }
        let info = request(host, "project.read", Some(project), None, json!({}))?;
        if info["id"] != project || info["headRevision"] != revision {
            return Err("EXPORT_VIEW_STALE".into());
        }
        let document = request(
            host,
            "document.read",
            Some(project),
            Some(revision),
            json!({"documentId":config}),
        )
        .map_err(|error| match error.as_str() {
            "VERSION_MISMATCH" | "REVISION_CONFLICT" | "NOT_FOUND" => "EXPORT_VIEW_STALE".into(),
            _ => error,
        })?;
        if document["documentId"] != config || document["revision"] != revision {
            return Err("EXPORT_VIEW_STALE".into());
        }
        if document["kind"] != "project.export"
            || document["schemaVersion"] != 2
            || document["body"]["target"] != "h5"
            || document["body"]["profileId"] != "h5-v1"
        {
            return Err("EXPORT_CONFIG_MISMATCH".into());
        }
        let entry_scene_id = document["body"]["entryScene"]["id"]
            .as_str()
            .filter(|id| uuid_text(id))
            .ok_or("CORE_CONTRACT_VIOLATION")?
            .to_owned();
        let version_id = document["versionId"]
            .as_str()
            .filter(|id| uuid_text(id))
            .ok_or("CORE_CONTRACT_VIOLATION")?
            .to_owned();
        Ok(Self {
            value: json!({"projectId":project,"branchId":branch,"headRevision":revision,
                "exportConfigDocumentId":config,"configVersionId":version_id}),
            registry: info["schemaCatalogHash"].clone(),
            version_id,
            entry_scene_id,
        })
    }

    pub(super) fn selection_hash(
        &self,
        route: Route,
        installation: &Installation,
    ) -> Result<String> {
        let value = json!({"format":"gg-editor-h5-route-selection/1","scope":self.value,
            "routeId":route.id(),"targetRulesetHash":route.ruleset(),"runtimeProfileId":route.profile(),
            "installationProjectionHash":installation.projection_hash(),"buildBindingHash":hash(&installation.binding_bytes)});
        Ok(hash(&digest_json(&value)?))
    }

    pub(super) fn capabilities(&self, host: &CoreHost) -> Result<Value> {
        let rows = Route::ALL
            .into_iter()
            .map(|route| route.capability(host, self))
            .collect::<Result<Vec<_>>>()?;
        Ok(
            json!({"targetProfileId":"h5-v1","buildType":"debug","defaultRouteId":Route::Base.id(),
            "scope":self.value,"routes":rows}),
        )
    }
}
