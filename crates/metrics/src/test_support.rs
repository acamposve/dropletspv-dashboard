use std::collections::HashMap;

use crate::series::{MetricSeries, MetricValue, MonitoringData, MonitoringResponse};

pub(crate) fn series(labels: &[(&str, &str)], values: &[(i64, f64)]) -> MetricSeries {
    MetricSeries {
        metric: labels
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<HashMap<_, _>>(),
        values: values
            .iter()
            .map(|(timestamp, value)| (*timestamp, MetricValue::Number(*value)))
            .collect(),
    }
}

pub(crate) fn response(result: Vec<MetricSeries>) -> MonitoringResponse {
    MonitoringResponse {
        data: MonitoringData {
            result,
            result_type: "matrix".to_owned(),
        },
        status: "success".to_owned(),
    }
}
