pub mod instrumented_reader;

#[macro_export]
macro_rules! luna_metric_counter {
    ($metric:ident, $category:expr, $target:expr $(, $key:expr => $val:expr)* $(,)?) => {
        #[cfg(feature = "o11y")]
        metrics::counter!(
            $crate::metrics::Metric::$metric.as_ref(),
            "category" => $category,
            "target" => $target
            $(, $key => $val)*
        ).increment(1);
    };
}

#[macro_export]
macro_rules! luna_metric_counter_increment {
    ($metric:ident, $increment:expr, $category:expr, $target:expr $(, $key:expr => $val:expr)* $(,)?) => {
        #[cfg(feature = "o11y")]
        metrics::counter!(
            $crate::metrics::Metric::$metric.as_ref(),
            "category" => $category,
            "target" => $target
            $(, $key => $val)*
        ).increment($increment);
    };
}

#[macro_export]
macro_rules! luna_metric_histogram_record {
    ($metric:ident, $value:expr, $category:expr, $target:expr $(, $key:expr => $val:expr)* $(,)?) => {
        #[cfg(feature = "o11y")]
        metrics::histogram!(
            $crate::metrics::Metric::$metric.as_ref(),
            "category" => $category,
            "target" => $target
            $(, $key => $val)*
        ).record($value);
    };
}
