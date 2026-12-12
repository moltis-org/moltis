//! Signed helper replies from the one-shot, supervisor-free status probe.
use {
    anyhow::{Result, ensure},
    serde::{Deserialize, Serialize},
};

#[derive(Deserialize, Serialize)]
#[serde(tag = "phase")]
pub(super) enum Preflight {
    #[serde(rename = "stopped")]
    Stopped(StoppedStatus),
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StoppedStatus {
    installed: bool,
    restore_ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    restore_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disk_readiness: Option<DiskReadiness>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wait_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_open: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    installer_attached: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_uncertain: Option<bool>,

    // Swift omits nil fields. Accept explicit null too, but no active identity.
    #[serde(default, rename = "supervisorID", skip_serializing)]
    _supervisor_id: (),
    #[serde(default, rename = "bootID", skip_serializing)]
    _boot_id: (),
    #[serde(default, rename = "leaseID", skip_serializing)]
    _lease_id: (),
    #[serde(default, rename = "generation", skip_serializing)]
    _generation: (),
    #[serde(default, rename = "owner", skip_serializing)]
    _owner: (),
    #[serde(default, rename = "installationProgress", skip_serializing)]
    _installation_progress: (),
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiskGrowth {
    guest_bytes: u64,
    restore_bytes: u64,
    staging_bytes: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiskReadiness {
    // Require named fields on the wire, never a positional sequence.
    #[serde(flatten)]
    growth: DiskGrowth,
    required_bytes: u64,
    free_bytes: u64,
    reserved_bytes: u64,
    available_bytes: u64,
    ready: bool,
}

impl Preflight {
    pub(super) fn decode(bytes: &[u8]) -> Result<Self> {
        let Self::Stopped(status) = serde_json::from_slice(bytes)?;
        ensure!(
            status.setup_open != Some(true)
                && status.installer_attached != Some(true)
                && status.input_uncertain != Some(true)
                && !(status.restore_ready && status.restore_error.is_some()),
            "Inconsistent stopped virtual Mac status"
        );
        // The helper reports only the limiting volume. A capacity lookup
        // failure has a wait reason and no sample, never a synthetic "ready".
        if let Some(disk) = &status.disk_readiness {
            let growth = &disk.growth;
            let required = growth
                .guest_bytes
                .checked_add(growth.restore_bytes)
                .and_then(|bytes| bytes.checked_add(growth.staging_bytes));
            ensure!(
                required == Some(disk.required_bytes)
                    && disk.required_bytes > 0
                    && disk.available_bytes == disk.free_bytes.saturating_sub(disk.reserved_bytes)
                    && disk.ready == (disk.required_bytes <= disk.available_bytes),
                "Inconsistent virtual Mac disk readiness"
            );
        }
        Ok(Self::Stopped(status))
    }
}

#[cfg(test)]
mod tests {
    use {
        crate::methods::services::guest::preflight::Preflight,
        serde_json::{Value, json},
    };

    fn ready() -> Value {
        json!({
            "phase":"stopped","installed":false,"restoreReady":true,
            "installerAttached":false,"setupOpen":false,"inputUncertain":false,
            "diskReadiness":{
                "guestBytes":32_u64 << 30,"restoreBytes":0,"stagingBytes":10_u64 << 30,
                "requiredBytes":42_u64 << 30,"freeBytes":50_u64 << 30,
                "reservedBytes":8_u64 << 30,"availableBytes":42_u64 << 30,"ready":true
            }
        })
    }

    fn round_trip(reply: &Value) -> anyhow::Result<Value> {
        let status = Preflight::decode(&serde_json::to_vec(reply)?)?;
        Ok(serde_json::to_value(status)?)
    }

    #[test]
    fn preflight_preserves_readiness_and_refusal_details() -> anyhow::Result<()> {
        let mut reply = ready();
        assert_eq!(round_trip(&reply)?, reply);
        reply["restoreReady"] = json!(false);
        reply["restoreError"] = json!("Incompatible restore");
        reply["waitReason"] = json!("disk");
        reply["diskReadiness"]["reservedBytes"] = json!(51_u64 << 30);
        reply["diskReadiness"]["availableBytes"] = json!(0);
        reply["diskReadiness"]["ready"] = json!(false);
        assert_eq!(round_trip(&reply)?, reply);
        let unknown = json!({
            "phase":"stopped","installed":true,"restoreReady":false,
            "waitReason":"diskCapacityUnknown","requestError":"Cannot verify storage"
        });
        assert_eq!(round_trip(&unknown)?, unknown);
        Ok(())
    }

    #[test]
    fn preflight_tolerates_legacy_omissions_and_ignores_unrecognized_fields() -> anyhow::Result<()>
    {
        let minimal = json!({"phase":"stopped","installed":true,"restoreReady":false});
        let mut reply = minimal.clone();
        reply["supervisorID"] = Value::Null;
        reply["futureField"] = json!({"ready":true});
        assert_eq!(round_trip(&reply)?, minimal);
        Ok(())
    }

    #[test]
    fn preflight_rejects_malformed_missing_wrong_type_or_live_state() {
        for bytes in [
            &b"{"[..],
            b"[]",
            br#"{"phase":"stopped","installed":false}"#,
            br#"{"phase":"stopped","restoreReady":false}"#,
            br#"{"installed":true,"restoreReady":false}"#,
            br#"{"phase":"stopped","installed":false,"restoreReady":true,"restoreReady":false}"#,
        ] {
            assert!(Preflight::decode(bytes).is_err());
        }
        for (field, value) in [
            ("phase", json!("running")),
            ("installed", json!(1)),
            ("restoreReady", json!("true")),
            ("restoreError", json!("Incompatible restore")),
            ("requestError", json!(false)),
            ("waitReason", json!(1)),
            ("supervisorID", json!("active")),
            ("supervisorID", json!(false)),
            ("owner", json!("human")),
            ("generation", json!("stale")),
            ("leaseID", json!("active")),
            ("bootID", json!("active")),
            ("installationProgress", json!(0.5)),
            ("inputUncertain", json!(true)),
            ("setupOpen", json!(true)),
            ("installerAttached", json!(true)),
            ("diskReadiness", json!({"ready":true})),
            ("diskReadiness", json!([32, 0, 10, 42, 50, 8, 42, true])),
            ("phase", json!({"stopped":null})),
        ] {
            let mut reply = ready();
            reply[field] = value;
            assert!(round_trip(&reply).is_err(), "{field}");
        }
    }

    #[test]
    fn preflight_rejects_invalid_disk_types_overflow_and_wrong_totals() {
        for (field, value) in [
            ("guestBytes", json!(-1)),
            ("restoreBytes", json!(u64::MAX)),
            ("requiredBytes", json!("42")),
            ("freeBytes", json!(0.5)),
            ("availableBytes", json!(0)),
            ("ready", json!(1)),
            ("ready", json!(false)),
        ] {
            let mut reply = ready();
            reply["diskReadiness"][field] = value;
            assert!(round_trip(&reply).is_err(), "{field}");
        }
    }
}
