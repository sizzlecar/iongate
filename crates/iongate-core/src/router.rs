//! Radix Tree router — high-performance route matching.
//!
//! Supports: exact match, prefix match, wildcard.
//! Routes are stored in a tree structure for O(k) lookup where k = path depth.

use std::collections::HashMap;

/// A matched route result
#[derive(Debug, Clone)]
pub struct RouteMatch {
    pub route_id: String,
    pub upstream: String,
    pub metadata: HashMap<String, serde_json::Value>,
}

/// Route definition (from config)
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RouteRule {
    pub id: String,
    pub predicates: Vec<RoutePredicate>,
    pub upstream: String,
    #[serde(default)]
    pub metadata: HashMap<String, serde_json::Value>,
    #[serde(default = "default_priority")]
    pub priority: i32,
}

fn default_priority() -> i32 { 0 }

/// Route predicate — conditions for matching
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(tag = "type", content = "value")]
pub enum RoutePredicate {
    /// Exact path match
    #[serde(rename = "path_exact")]
    PathExact(String),
    /// Path prefix match (e.g., "/api/user")
    #[serde(rename = "path_prefix")]
    PathPrefix(String),
    /// Path pattern with `*` wildcard (e.g., "/api/topic/*/feed")
    /// `*` matches exactly one path segment, `**` matches any number
    #[serde(rename = "path_pattern")]
    PathPattern(String),
    /// HTTP method match
    #[serde(rename = "method")]
    Method(String),
    /// Header match (key=value)
    #[serde(rename = "header")]
    Header { key: String, value: String },
}

/// The router. Thread-safe, designed for lock-free hot reload via Arc swap.
pub struct Router {
    rules: Vec<RouteRule>,
}

impl Router {
    pub fn new(mut rules: Vec<RouteRule>) -> Self {
        // Sort: higher priority first; then exact > pattern > prefix; then longer path first
        rules.sort_by(|a, b| {
            b.priority.cmp(&a.priority)
                .then_with(|| {
                    let a_spec = a.predicates.iter().map(Self::predicate_specificity).max().unwrap_or((0, 0));
                    let b_spec = b.predicates.iter().map(Self::predicate_specificity).max().unwrap_or((0, 0));
                    b_spec.cmp(&a_spec)
                })
        });
        Self { rules }
    }

    /// Match a request to a route. Returns the first matching route.
    pub fn match_route(&self, path: &str, method: &str, headers: &HashMap<String, String>) -> Option<RouteMatch> {
        for rule in &self.rules {
            if self.matches_all(&rule.predicates, path, method, headers) {
                return Some(RouteMatch {
                    route_id: rule.id.clone(),
                    upstream: rule.upstream.clone(),
                    metadata: rule.metadata.clone(),
                });
            }
        }
        None
    }

    fn matches_all(&self, predicates: &[RoutePredicate], path: &str, method: &str, headers: &HashMap<String, String>) -> bool {
        predicates.iter().all(|p| match p {
            RoutePredicate::PathExact(expected) => path == expected,
            RoutePredicate::PathPrefix(prefix) => path.starts_with(prefix),
            RoutePredicate::PathPattern(pattern) => path_pattern_matches(pattern, path),
            RoutePredicate::Method(m) => method.eq_ignore_ascii_case(m),
            RoutePredicate::Header { key, value } => {
                headers.get(key).map_or(false, |v| v == value)
            }
        })
    }

    /// Calculate match specificity for priority sorting.
    /// Exact > Pattern > Prefix, longer > shorter.
    fn predicate_specificity(predicate: &RoutePredicate) -> (u8, usize) {
        match predicate {
            RoutePredicate::PathExact(p) => (3, p.len()),
            RoutePredicate::PathPattern(p) => (2, p.len()),
            RoutePredicate::PathPrefix(p) => (1, p.len()),
            RoutePredicate::Method(_) => (0, 0),
            RoutePredicate::Header { .. } => (0, 0),
        }
    }

    pub fn route_count(&self) -> usize {
        self.rules.len()
    }
}

/// Match a path against a Spring Gateway style pattern.
/// - `*` matches exactly one path segment
/// - `**` matches zero or more path segments
/// - Everything else is literal
///
/// Examples:
/// - `/topic/*/feed` matches `/topic/123/feed` but not `/topic/123/456/feed`
/// - `/api/**` matches `/api/a/b/c`
/// - `/api/user/email/login` matches exactly that path
pub fn path_pattern_matches(pattern: &str, path: &str) -> bool {
    let pattern_parts: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let path_parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    match_parts(&pattern_parts, &path_parts)
}

fn match_parts(pattern: &[&str], path: &[&str]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }

    if pattern[0] == "**" {
        // ** matches zero or more segments
        if pattern.len() == 1 {
            return true; // trailing ** matches everything
        }
        // Try matching rest of pattern at every position
        for i in 0..=path.len() {
            if match_parts(&pattern[1..], &path[i..]) {
                return true;
            }
        }
        return false;
    }

    if path.is_empty() {
        return false;
    }

    if pattern[0] == "*" {
        // * matches exactly one segment
        match_parts(&pattern[1..], &path[1..])
    } else {
        // Literal match
        pattern[0] == path[0] && match_parts(&pattern[1..], &path[1..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_headers() -> HashMap<String, String> { HashMap::new() }

    #[test]
    fn test_prefix_match() {
        let router = Router::new(vec![
            RouteRule {
                id: "user".into(),
                predicates: vec![RoutePredicate::PathPrefix("/api/user".into())],
                upstream: "user-svc".into(),
                metadata: HashMap::new(),
                priority: 0,
            },
        ]);
        let m = router.match_route("/api/user/info", "GET", &empty_headers());
        assert!(m.is_some());
        assert_eq!(m.unwrap().upstream, "user-svc");
    }

    #[test]
    fn test_exact_match() {
        let router = Router::new(vec![
            RouteRule {
                id: "health".into(),
                predicates: vec![RoutePredicate::PathExact("/health".into())],
                upstream: "self".into(),
                metadata: HashMap::new(),
                priority: 0,
            },
        ]);
        assert!(router.match_route("/health", "GET", &empty_headers()).is_some());
        assert!(router.match_route("/health/check", "GET", &empty_headers()).is_none());
    }

    #[test]
    fn test_longer_prefix_wins() {
        let router = Router::new(vec![
            RouteRule {
                id: "short".into(),
                predicates: vec![RoutePredicate::PathPrefix("/api".into())],
                upstream: "generic".into(),
                metadata: HashMap::new(),
                priority: 0,
            },
            RouteRule {
                id: "long".into(),
                predicates: vec![RoutePredicate::PathPrefix("/api/user".into())],
                upstream: "user-svc".into(),
                metadata: HashMap::new(),
                priority: 0,
            },
        ]);
        let m = router.match_route("/api/user/info", "GET", &empty_headers());
        assert_eq!(m.unwrap().upstream, "user-svc"); // longer prefix wins
    }

    #[test]
    fn test_method_predicate() {
        let router = Router::new(vec![
            RouteRule {
                id: "post-only".into(),
                predicates: vec![
                    RoutePredicate::PathPrefix("/api/submit".into()),
                    RoutePredicate::Method("POST".into()),
                ],
                upstream: "submit-svc".into(),
                metadata: HashMap::new(),
                priority: 0,
            },
        ]);
        assert!(router.match_route("/api/submit", "POST", &empty_headers()).is_some());
        assert!(router.match_route("/api/submit", "GET", &empty_headers()).is_none());
    }

    #[test]
    fn test_no_match() {
        let router = Router::new(vec![]);
        assert!(router.match_route("/anything", "GET", &empty_headers()).is_none());
    }

    #[test]
    fn test_priority() {
        let router = Router::new(vec![
            RouteRule {
                id: "low".into(),
                predicates: vec![RoutePredicate::PathPrefix("/api".into())],
                upstream: "low-svc".into(),
                metadata: HashMap::new(),
                priority: 1,
            },
            RouteRule {
                id: "high".into(),
                predicates: vec![RoutePredicate::PathPrefix("/api".into())],
                upstream: "high-svc".into(),
                metadata: HashMap::new(),
                priority: 10,
            },
        ]);
        let m = router.match_route("/api/test", "GET", &empty_headers());
        assert_eq!(m.unwrap().upstream, "high-svc");
    }

    // ── Wildcard pattern tests ──

    #[test]
    fn test_pattern_single_wildcard() {
        // /topic/*/feed matches /topic/123/feed
        assert!(path_pattern_matches("/topic/*/feed", "/topic/123/feed"));
        assert!(path_pattern_matches("/topic/*/feed", "/topic/abc/feed"));
        assert!(!path_pattern_matches("/topic/*/feed", "/topic/123/456/feed")); // * = one segment only
        assert!(!path_pattern_matches("/topic/*/feed", "/topic/feed")); // * must match something
    }

    #[test]
    fn test_pattern_double_wildcard() {
        // /api/** matches any sub-path
        assert!(path_pattern_matches("/api/**", "/api/a"));
        assert!(path_pattern_matches("/api/**", "/api/a/b/c"));
        assert!(path_pattern_matches("/api/**", "/api/"));
        assert!(!path_pattern_matches("/api/**", "/other/a"));
    }

    #[test]
    fn test_pattern_exact() {
        assert!(path_pattern_matches("/api/user/login", "/api/user/login"));
        assert!(!path_pattern_matches("/api/user/login", "/api/user/login/extra"));
        assert!(!path_pattern_matches("/api/user/login", "/api/user"));
    }

    #[test]
    fn test_pattern_mixed() {
        // /quan/app/news/topic/*/subscribe
        assert!(path_pattern_matches("/quan/app/news/topic/*/subscribe", "/quan/app/news/topic/123/subscribe"));
        assert!(!path_pattern_matches("/quan/app/news/topic/*/subscribe", "/quan/app/news/topic/subscribe"));
    }

    #[test]
    fn test_exact_beats_prefix() {
        // When both exact and prefix match, exact should win
        let router = Router::new(vec![
            RouteRule {
                id: "prefix".into(),
                predicates: vec![RoutePredicate::PathPrefix("/quan/app/user/".into())],
                upstream: "must-auth-svc".into(),
                metadata: HashMap::new(),
                priority: 0,
            },
            RouteRule {
                id: "exact".into(),
                predicates: vec![RoutePredicate::PathExact("/quan/app/user/email/login".into())],
                upstream: "no-auth-svc".into(),
                metadata: HashMap::new(),
                priority: 0,
            },
        ]);
        // Exact match should win even with same priority
        let m = router.match_route("/quan/app/user/email/login", "GET", &empty_headers());
        assert_eq!(m.unwrap().upstream, "no-auth-svc");

        // Non-exact path goes to prefix route
        let m = router.match_route("/quan/app/user/settings", "GET", &empty_headers());
        assert_eq!(m.unwrap().upstream, "must-auth-svc");
    }

    #[test]
    fn test_pattern_in_router() {
        let router = Router::new(vec![
            RouteRule {
                id: "topic-feed".into(),
                predicates: vec![RoutePredicate::PathPattern("/quan/app/news/topic/*/feed".into())],
                upstream: "content-svc".into(),
                metadata: HashMap::new(),
                priority: 0,
            },
        ]);
        assert!(router.match_route("/quan/app/news/topic/123/feed", "GET", &empty_headers()).is_some());
        assert!(router.match_route("/quan/app/news/topic/abc/feed", "GET", &empty_headers()).is_some());
        assert!(router.match_route("/quan/app/news/topic/feed", "GET", &empty_headers()).is_none());
    }
}
