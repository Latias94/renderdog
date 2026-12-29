use crate::{
    Result,
    cli::{Assertion, params},
    daemon::Manager,
    protocol::methods,
};
use serde_json::{Value, json};

pub fn run(manager: &Manager<'_>, assertion: &Assertion) -> Result<(Value, bool)> {
    let session = manager.open(None, false, false)?;
    match assertion {
        Assertion::Pixel {
            pixel,
            expect,
            tolerance,
        } => {
            let response = manager.rpc(&session, methods::PICK, params(pixel))?;
            let rgba = response
                .get("rgba_f32")
                .or_else(|| response.get("rgba"))
                .unwrap_or(&response);
            let actual: [f64; 4] = serde_json::from_value(rgba.clone())
                .map_err(|_| "pick returned invalid RGBA channels")?;
            let pass = actual
                .iter()
                .zip(expect)
                .all(|(a, b)| (a - b).abs() <= *tolerance);
            Ok((
                json!({"pass":pass,"actual":actual,"expect":expect,"tolerance":tolerance}),
                pass,
            ))
        }
        Assertion::Count { filter, bounds } => {
            let response = manager.rpc(&session, methods::ACTIONS, params(filter))?;
            let count = response["count"]
                .as_u64()
                .or_else(|| {
                    response
                        .get("actions")
                        .unwrap_or(&response)
                        .as_array()
                        .map(|a| a.len() as u64)
                })
                .ok_or("actions returned no count")?;
            let pass = bounds.eq.is_none_or(|n| count == n)
                && bounds.min.is_none_or(|n| count >= n)
                && bounds.max.is_none_or(|n| count <= n);
            Ok((
                params(
                    json!({"pass":pass,"count":count,"eq":bounds.eq,"min":bounds.min,"max":bounds.max}),
                ),
                pass,
            ))
        }
    }
}
