use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;

/// DigitalOcean Monitoring response envelope.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MonitoringResponse {
    pub data: MonitoringData,
    pub status: String,
}

impl MonitoringResponse {
    /// Returns true only when the Monitoring API reports a successful query.
    pub fn is_success(&self) -> bool {
        self.status == "success"
    }
}

/// Monitoring result matrix.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MonitoringData {
    pub result: Vec<MetricSeries>,
    #[serde(rename = "resultType")]
    pub result_type: String,
}

/// One labelled time series.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MetricSeries {
    pub metric: HashMap<String, String>,
    pub values: Vec<(i64, MetricValue)>,
}

/// Monitoring values are delivered as numeric strings, but accepting numbers
/// keeps the boundary tolerant of minor API representation changes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum MetricValue {
    Text(String),
    Number(f64),
}

impl MetricValue {
    /// Parses one value, retaining only finite numbers.
    pub fn parse(&self) -> Option<f64> {
        let value = match self {
            Self::Text(text) => text.parse::<f64>().ok()?,
            Self::Number(value) => *value,
        };
        value.is_finite().then_some(value)
    }
}

impl MetricSeries {
    /// Returns the `host_id` label.
    pub fn host_id(&self) -> Option<&str> {
        self.metric.get("host_id").map(String::as_str)
    }

    /// Returns an arbitrary label.
    pub fn label(&self, key: &str) -> Option<&str> {
        self.metric.get(key).map(String::as_str)
    }

    /// Parses valid points into a time-indexed map.
    pub fn parsed_values(&self) -> BTreeMap<i64, f64> {
        self.values
            .iter()
            .filter_map(|(timestamp, value)| value.parse().map(|value| (*timestamp, value)))
            .collect()
    }

    /// Returns the latest valid point in this series.
    pub fn latest(&self) -> Option<(i64, f64)> {
        self.parsed_values()
            .last_key_value()
            .map(|(timestamp, value)| (*timestamp, *value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_response_shape() {
        let response: MonitoringResponse = serde_json::from_str(
            r#"{
                "data": {
                    "result": [{
                        "metric": {"host_id": "222651441", "mode": "idle"},
                        "values": [[1635386880, "122901.18"], [1635387000, 123020.92]]
                    }],
                    "resultType": "matrix"
                },
                "status": "success"
            }"#,
        )
        .unwrap();

        assert!(response.is_success());
        assert_eq!(response.data.result_type, "matrix");
        let series = &response.data.result[0];
        assert_eq!(series.host_id(), Some("222651441"));
        assert_eq!(series.label("mode"), Some("idle"));
        assert_eq!(series.latest(), Some((1_635_387_000, 123_020.92)));
    }

    #[test]
    fn retains_only_finite_numeric_values() {
        let series = MetricSeries {
            metric: HashMap::new(),
            values: vec![
                (1, MetricValue::Text("1.5".to_owned())),
                (2, MetricValue::Text("NaN".to_owned())),
                (3, MetricValue::Text("not-a-number".to_owned())),
                (4, MetricValue::Number(f64::INFINITY)),
                (5, MetricValue::Number(2.0)),
            ],
        };

        assert_eq!(
            series.parsed_values().into_iter().collect::<Vec<_>>(),
            vec![(1, 1.5), (5, 2.0)]
        );
    }
}
