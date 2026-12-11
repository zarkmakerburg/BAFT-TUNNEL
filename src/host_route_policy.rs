//! Proposed host-v2 route policy, not a live Agent authorization handler.
use crate::operator_auth::Role;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
enum Method {
    Get,
    Post,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Authorization {
    Fixed { minimum_role: Role },
    // An empty struct variant applies deny_unknown_fields; a unit variant ignores content.
    ServerOwnedStep {},
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    id: String,
    method: Method,
    path_template: String,
    authorization: Authorization,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    contract_version: u32,
    availability: String,
    routes: Vec<Route>,
}

const SOURCE: &str = include_str!("../contracts/host-v2/route-policy.json");

fn contract() -> Contract {
    serde_json::from_str(SOURCE).expect("proposed host-v2 policy must parse")
}

#[cfg(test)]
mod tests {
    use super::{Authorization, Method, Role, contract};
    use crate::operator_auth::required_role;
    use std::collections::BTreeSet;

    #[test]
    fn proposed_routes_are_unique_and_complete() {
        let contract = contract();
        assert_eq!(contract.contract_version, 2);
        assert_eq!(contract.availability, "proposed");
        let expected = [
            ("host_inventory", Method::Get, "/v2/host"),
            (
                "engine_install",
                Method::Post,
                "/v2/host/engines/{engine}/install",
            ),
            (
                "tunnel_prepare",
                Method::Post,
                "/v2/host/tunnels/{instance}/prepare",
            ),
            (
                "tunnel_pair",
                Method::Post,
                "/v2/host/tunnels/{instance}/pair",
            ),
            (
                "tunnel_commit",
                Method::Post,
                "/v2/host/tunnels/{instance}/commit",
            ),
            (
                "tunnel_manage",
                Method::Post,
                "/v2/host/tunnels/{instance}/manage",
            ),
            (
                "diagnostics_read",
                Method::Get,
                "/v2/host/tunnels/{instance}/diagnostics",
            ),
            (
                "diagnostics_run",
                Method::Post,
                "/v2/host/tunnels/{instance}/diagnostics",
            ),
            (
                "operation_detail",
                Method::Get,
                "/v2/host/operations/{operation_id}",
            ),
            ("operation_list", Method::Get, "/v2/host/operations"),
            ("workflow_list", Method::Get, "/v2/host/workflows"),
            (
                "workflow_detail",
                Method::Get,
                "/v2/host/workflows/{workflow_id}",
            ),
            (
                "workflow_prepare",
                Method::Post,
                "/v2/host/workflows/{workflow_id}/prepare",
            ),
            (
                "workflow_manage",
                Method::Post,
                "/v2/host/workflows/{workflow_id}/manage",
            ),
            ("metadata_update", Method::Post, "/v2/host/metadata"),
            ("import_prepare", Method::Post, "/v2/host/imports/prepare"),
            ("import_commit", Method::Post, "/v2/host/imports/commit"),
        ];
        assert_eq!(contract.routes.len(), expected.len());
        let mut ids = BTreeSet::new();
        let mut method_paths = BTreeSet::new();
        for route in &contract.routes {
            assert!(ids.insert(route.id.as_str()), "duplicate route id");
            let method = match route.method {
                Method::Get => "GET",
                Method::Post => "POST",
            };
            assert!(
                method_paths.insert((method, route.path_template.as_str())),
                "duplicate method/path"
            );
            assert!(
                expected.contains(&(
                    route.id.as_str(),
                    route.method,
                    route.path_template.as_str()
                )),
                "unexpected route: {}",
                route.id
            );
        }
    }

    #[test]
    fn route_roles_preserve_owner_boundary_and_defer_workflow_management() {
        for route in contract().routes {
            let expected = match route.id.as_str() {
                "host_inventory" | "diagnostics_read" | "operation_detail" | "operation_list"
                | "workflow_list" | "workflow_detail" => Authorization::Fixed {
                    minimum_role: Role::Viewer,
                },
                "diagnostics_run" => Authorization::Fixed {
                    minimum_role: Role::Operator,
                },
                "tunnel_pair" => Authorization::Fixed {
                    minimum_role: Role::Owner,
                },
                "engine_install" | "tunnel_prepare" | "tunnel_commit" | "tunnel_manage"
                | "workflow_prepare" | "metadata_update" | "import_prepare" | "import_commit" => {
                    Authorization::Fixed {
                        minimum_role: Role::Administrator,
                    }
                }
                "workflow_manage" => Authorization::ServerOwnedStep {},
                other => panic!("unclassified route: {other}"),
            };
            assert_eq!(route.authorization, expected, "route {}", route.id);
        }
    }

    #[test]
    fn proposal_does_not_grant_live_session_access() {
        for route in contract().routes {
            let path = route
                .path_template
                .replace("{engine}", "baft")
                .replace("{instance}", "example")
                .replace("{operation_id}", "example-op")
                .replace("{workflow_id}", "example-workflow");
            let method = match route.method {
                Method::Get => "GET",
                Method::Post => "POST",
            };
            assert_eq!(
                required_role(method, &path),
                None,
                "proposal unexpectedly enabled {method} {path}"
            );
        }
    }

    #[test]
    fn dynamic_policy_cannot_be_decoded_as_a_static_grant() {
        assert!(
            serde_json::from_str::<Authorization>(
                r#"{"kind":"server_owned_step","minimum_role":"administrator"}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<Authorization>(r#"{"kind":"fixed","minimum_role":"superuser"}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<Authorization>(r#"{"kind":"fixed"}"#).is_err());
    }
}
