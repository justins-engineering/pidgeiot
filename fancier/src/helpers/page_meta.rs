// Browser-tab titles, read from the same `page-meta.json` that
// scripts/build-release.sh bakes into each prerendered page. Sharing the file
// is the point: a prerendered page's <title> and the title a client-side
// navigation sets are otherwise written in two languages, in two files, and
// nothing would catch them disagreeing except noticing the tab.
//
// Only titles are read here. The descriptions and canonicals in that file are
// crawler-facing, and crawlers read the prerendered HTML the build script
// writes -- shipping them in the wasm bundle too would pay for them on every
// page load and change nothing.
use crate::Route;
use crate::views::STORIES;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct PageMeta {
  pages: HashMap<String, PageEntry>,
}

impl PageMeta {
  /// The name for routes with no SEO title of their own. The landing page's
  /// title is already the brand line, so it is reused rather than written
  /// down a second time and left to drift.
  fn brand_title(&self) -> &str {
    self
      .pages
      .get("/")
      .map(|page| page.title.as_str())
      // Dioxus.toml's shell title, and unreachable while the tests below
      // hold: they require an entry for the landing page.
      .unwrap_or("PidgeIoT")
  }
}

/// `description` and the file's other keys are deliberately absent: serde
/// ignores what it isn't asked for, so the build script can carry fields this
/// crate has no reason to compile in.
#[derive(Deserialize)]
struct PageEntry {
  title: String,
}

static META: LazyLock<PageMeta> = LazyLock::new(|| {
  serde_json::from_str(include_str!("../../page-meta.json"))
    .expect("page-meta.json is not valid page metadata")
});

/// A route's browser-tab title.
///
/// Public pages resolve to the exact SEO title their prerendered HTML
/// carries, keyed on the same path string the build script uses, so
/// navigating to a page and loading it cold can never show different titles.
/// Auth-gated and Kratos-flow routes are noindex and have no SEO title, so
/// they get a short name here instead -- worth having, since these are the
/// pages a user is most likely to have several of open at once.
pub fn page_title(route: &Route) -> String {
  let app_page = match route {
    Route::Dashboard {} => Some("Dashboard"),
    Route::DashboardList {} => Some("Dashboards"),
    Route::DashboardView { .. } => Some("Dashboard"),
    Route::Flocks {} => Some("Flocks"),
    Route::Pigeons { .. } => Some("Pigeons"),
    Route::PigeonView { .. } => Some("Pigeon"),
    Route::Orgs {} => Some("Organizations"),
    Route::OrgView { .. } => Some("Organization"),
    Route::SessionInfo {} => Some("Session"),
    Route::SettingsFlow { .. } => Some("Account settings"),
    Route::InviteAccept { .. } => Some("Accept invite"),
    Route::LoginFlow { .. } => Some("Sign in"),
    Route::RegisterFlow { .. } => Some("Create an account"),
    Route::VerificationFlow { .. } => Some("Verify your email"),
    Route::RecoveryFlow { .. } => Some("Recover your account"),
    Route::SetSessionCookie { .. } => Some("Signing in"),
    Route::ServerError { .. } => Some("Something went wrong"),
    Route::Unauthorized {} => Some("Not authorized"),
    Route::PageNotFound { .. } => Some("Page not found"),
    // A slug off the manifest renders the not-found page, so its tab says so.
    Route::StoryPage { slug } if !STORIES.iter().any(|story| story.slug == slug) => {
      Some("Page not found")
    }
    _ => None,
  };

  match app_page {
    Some(name) => format!("{name} | PidgeIoT"),
    None => META
      .pages
      .get(&route.to_string())
      .map(|page| page.title.clone())
      .unwrap_or_else(|| META.brand_title().to_string()),
  }
}

// These are the join between the JSON and the router. Both halves are easy to
// break silently: a page renamed in the router keeps its old key in the JSON
// and quietly serves the brand title, and a page added to the router without a
// JSON entry does the same.
#[cfg(test)]
mod page_meta_matches_the_router {
  use super::{META, STORIES, page_title};
  use crate::Route;
  use std::str::FromStr;

  /// Every public page, listed so that adding one to the router without a
  /// title is a test failure rather than a silent fallback to the brand name.
  /// The story pages come from the manifest, one per published post.
  fn public_routes() -> Vec<Route> {
    let mut routes = vec![
      Route::Index {},
      Route::FeaturesPage {},
      Route::HowItWorksPage {},
      Route::UseCasesPage {},
      Route::HardwareMakersPage {},
      Route::PricingPage {},
      Route::SelfHostingPage {},
      Route::DocumentationPage {},
      Route::ApiReferencePage {},
      Route::Architecture {},
      Route::GettingStartedPage {},
      Route::DemoPage {},
      Route::StoriesIndex {},
      Route::OpenSourcePage {},
      Route::AboutUs {},
      Route::ContactPage {},
      Route::PrivacyPage {},
      Route::TermsPage {},
      Route::DpaPage {},
      Route::SubprocessorsPage {},
    ];
    routes.extend(STORIES.iter().map(|story| Route::StoryPage {
      slug: story.slug.to_string(),
    }));
    routes
  }

  #[test]
  fn every_json_key_is_a_route_that_renders_to_that_exact_path() {
    for path in META.pages.keys() {
      let route = Route::from_str(path)
        .unwrap_or_else(|_| panic!("page-meta.json has {path}, which the router does not parse"));
      assert_eq!(
        &route.to_string(),
        path,
        "page-meta.json keys {path}, but the router writes that route as {route}"
      );
    }
  }

  #[test]
  fn every_public_route_has_its_own_title() {
    for route in public_routes() {
      assert!(
        META.pages.contains_key(&route.to_string()),
        "{route} has no page-meta.json entry, so its tab would read as the bare brand name"
      );
    }
  }

  #[test]
  fn public_and_app_routes_cover_the_same_ground_as_the_json() {
    assert_eq!(
      META.pages.len(),
      public_routes().len(),
      "page-meta.json and the public route list disagree on how many public pages there are"
    );
  }

  #[test]
  fn app_routes_are_named_rather_than_falling_back() {
    let title = page_title(&Route::Dashboard {});
    assert_eq!(title, "Dashboard | PidgeIoT");
    assert_ne!(page_title(&Route::Unauthorized {}), META.brand_title());
  }

  #[test]
  fn a_public_route_resolves_to_its_seo_title() {
    assert_eq!(
      page_title(&Route::PricingPage {}),
      "Pricing: Ten Devices Free for Good | PidgeIoT"
    );
  }

  // A post's route carries its slug, so it is keyed by the path it renders
  // to, like every other public page; an unknown slug is the 404 page and
  // is titled as one.
  #[test]
  fn a_story_resolves_to_its_own_title() {
    for story in STORIES {
      let route = Route::StoryPage {
        slug: story.slug.to_string(),
      };
      assert_ne!(
        page_title(&route),
        META.brand_title(),
        "{route} has no title of its own"
      );
    }
    let unknown = Route::StoryPage {
      slug: "no-such-post".to_string(),
    };
    assert_eq!(page_title(&unknown), "Page not found | PidgeIoT");
  }

  /// A markdown-negotiable route lives in two config files besides the
  /// route table: the worker's path list decides whether the request
  /// reaches the negotiator at all, and the header file advertises the
  /// variant. A route missing from either negotiates as HTML and nothing
  /// says so, which is why this walks every page rather than the four this
  /// module adds.
  #[test]
  fn every_negotiable_route_place_agrees() {
    let meta: serde_json::Value = serde_json::from_str(include_str!("../../page-meta.json"))
      .expect("page-meta.json is not valid JSON");
    let pages = meta["pages"]
      .as_object()
      .expect("page-meta.json has no pages map");
    let wrangler = include_str!("../../wrangler.toml");
    let headers = include_str!("../../public/_headers");

    for route in pages.keys() {
      // A post is covered by one glob rather than a line apiece, so
      // publishing one touches no config. views::stories checks the globs
      // and each post's own entries.
      let post = route.starts_with("/stories/") && route != "/stories/";
      if !post {
        let mut block = String::with_capacity(route.len() * 2 + 58);
        block.push_str(route);
        block.push_str("\n  Link: <");
        block.push_str(route);
        block.push_str("index.md>; rel=\"alternate\"; type=\"text/markdown\"");
        assert!(
          headers.contains(&block),
          "public/_headers does not advertise the markdown variant of {route}"
        );
      }
      if post || route == "/stories/" {
        continue;
      }

      // Both slash forms, so an agent asking without the slash negotiates
      // immediately rather than only after the redirect. The root has one.
      let bare = route.trim_end_matches('/');
      let forms = if bare.is_empty() {
        ["/", "/"]
      } else {
        [bare, route.as_str()]
      };
      for form in forms {
        let mut entry = String::with_capacity(form.len() + 3);
        entry.push('"');
        entry.push_str(form);
        entry.push_str("\",");
        assert!(
          wrangler.contains(&entry),
          "wrangler.toml's run_worker_first lacks {entry} so {route} never reaches the negotiator"
        );
      }
    }
  }
}
