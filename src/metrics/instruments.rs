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
        // See luna_metric_counter_increment.
        #[cfg(not(feature = "o11y"))]
        let _ = || {
            let _ = (&$category, &$target $(, &$val)*);
        };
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
        // Without o11y the call above is compiled out; reference the value in a closure that is
        // never called, so variables that only feed metrics don't trigger unused warnings.
        #[cfg(not(feature = "o11y"))]
        let _ = || $increment;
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
        // See luna_metric_counter_increment.
        #[cfg(not(feature = "o11y"))]
        let _ = || $value;
    };
}
