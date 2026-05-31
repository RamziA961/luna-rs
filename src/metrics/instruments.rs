pub mod instrumented_reader;

#[macro_export]
macro_rules! luna_metric_counter {
    ($metric:expr, $category:expr, $target:expr $(, $key:expr => $val:expr)* $(,)?) => {
        metrics::counter!(
            $metric.as_ref(),
            "category" => $category,
            "target" => $target
            $(, $key => $val)*
        ).increment(1);
    };
}

#[macro_export]
macro_rules! luna_metric_counter_increment {
    ($metric:expr, $increment:expr, $category:expr, $target:expr $(, $key:expr => $val:expr)* $(,)?) => {
        metrics::counter!(
            $metric.as_ref(),
            "category" => $category,
            "target" => $target
            $(, $key => $val)*
        ).increment($increment);
    };
}

#[macro_export]
macro_rules! luna_metric_histogram_record {
    ($metric:expr, $value:expr, $category:expr, $target:expr $(, $key:expr => $val:expr)* $(,)?) => {
        metrics::histogram!(
            $metric.as_ref(),
            "category" => $category,
            "target" => $target
            $(, $key => $val)*
        ).record($value);
    };
}
