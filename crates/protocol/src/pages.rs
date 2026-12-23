//! The pages a feature opens in a center tab of the app's web engine. They
//! are the app's own: not wire types, and never sent to the daemon.

/// A page a feature draws in a tab of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FeaturePage {
    /// The flow designer.
    Flow,
}

impl FeaturePage {
    /// The page's file in the app's web folder.
    pub fn html(self) -> &'static str {
        match self {
            FeaturePage::Flow => "flow.html",
        }
    }

    /// Its name, for a log.
    pub fn name(self) -> &'static str {
        match self {
            FeaturePage::Flow => "flow",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flow_page_is_its_own_file() {
        assert_eq!(FeaturePage::Flow.html(), "flow.html");
    }
}
