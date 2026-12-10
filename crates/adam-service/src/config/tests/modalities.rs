//! Tests of the input modalities and image settings.

use super::*;

#[test]
fn input_modalities_parse_and_refuse() {
    use adam_model::ImageOrigin;
    let mut vars = model_vars();
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.images, None, "text only is the default");
    for text in ["text", " TEXT ", "  "] {
        vars.insert("MODEL_INPUT_MODALITIES", text);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{text}: {problems:?}");
        assert_eq!(model.images, None, "{text}");
    }
    for both in ["text,image", "image, text"] {
        vars.insert("MODEL_INPUT_MODALITIES", both);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{both}: {problems:?}");
        let limits = model.images.expect("images");
        assert_eq!(limits.max_bytes, 1_048_576);
        assert_eq!(limits.max_count, 8);
        assert_eq!(limits.max_side, 4096);
        assert_eq!(
            limits.sources,
            std::collections::BTreeSet::from([ImageOrigin::Person, ImageOrigin::Workspace])
        );
    }
    vars.insert("MODEL_INPUT_MODALITIES", "text,image");
    vars.insert("MODEL_IMAGE_MAX_BYTES", "4194304");
    vars.insert("MODEL_IMAGE_MAX_COUNT", "8");
    vars.insert("MODEL_IMAGE_MAX_SIDE", "64");
    vars.insert("MODEL_IMAGE_SOURCES", "mcp, person");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    let limits = model.images.expect("images");
    assert_eq!(
        (limits.max_bytes, limits.max_count, limits.max_side),
        (4_194_304, 8, 64)
    );
    assert!(limits.sources.contains(&ImageOrigin::Mcp));
    assert!(!limits.sources.contains(&ImageOrigin::Workspace));

    for (name, bad) in [
        ("MODEL_INPUT_MODALITIES", "image"),
        ("MODEL_INPUT_MODALITIES", "text,audio"),
        ("MODEL_INPUT_MODALITIES", "text,,image"),
        ("MODEL_IMAGE_MAX_BYTES", "0"),
        ("MODEL_IMAGE_MAX_BYTES", "4194305"),
        ("MODEL_IMAGE_MAX_COUNT", "0"),
        ("MODEL_IMAGE_MAX_COUNT", "33"),
        ("MODEL_IMAGE_MAX_SIDE", "63"),
        ("MODEL_IMAGE_MAX_SIDE", "16385"),
        ("MODEL_IMAGE_MAX_SIDE", "big"),
        ("MODEL_IMAGE_SOURCES", "person,web"),
        ("MODEL_IMAGE_SOURCES", ""),
    ] {
        let mut vars = model_vars();
        vars.insert("MODEL_INPUT_MODALITIES", "text,image");
        vars.insert(name, bad);
        let (_, problems) = model_problems(&vars);
        // A blank value is unset.
        if bad.is_empty() {
            assert!(problems.is_empty(), "{name}={bad:?}: {problems:?}");
        } else {
            assert!(mentions(&problems, name), "{name}={bad:?}: {problems:?}");
        }
    }
}

#[test]
fn a_request_may_carry_at_most_32_mib_of_images() {
    let with = |bytes: &'static str, count: &'static str| {
        let mut vars = model_vars();
        vars.insert("MODEL_INPUT_MODALITIES", "text,image");
        vars.insert("MODEL_IMAGE_MAX_BYTES", bytes);
        vars.insert("MODEL_IMAGE_MAX_COUNT", count);
        model_problems(&vars).1
    };
    // The defaults and the edge pass; one image more than fits is exit 78 naming both variables.
    assert!(with("1048576", "8").is_empty());
    assert!(with("4194304", "8").is_empty());
    assert!(with("1048576", "32").is_empty());
    for (bytes, count) in [("4194304", "9"), ("1048577", "32"), ("4194304", "32")] {
        let problems = with(bytes, count);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("MODEL_IMAGE_MAX_BYTES"),
            "{problems:?}"
        );
        assert!(
            problems[0].contains("MODEL_IMAGE_MAX_COUNT"),
            "{problems:?}"
        );
    }
}

#[test]
fn image_settings_without_image_are_a_problem() {
    for name in [
        "MODEL_IMAGE_MAX_BYTES",
        "MODEL_IMAGE_MAX_COUNT",
        "MODEL_IMAGE_MAX_SIDE",
        "MODEL_IMAGE_SOURCES",
    ] {
        for modalities in [None, Some("text")] {
            let mut vars = model_vars();
            if let Some(m) = modalities {
                vars.insert("MODEL_INPUT_MODALITIES", m);
            }
            vars.insert(name, "person");
            let (model, problems) = model_problems(&vars);
            assert_eq!(problems.len(), 1, "{name}: {problems:?}");
            assert!(mentions(&problems, name), "{problems:?}");
            assert_eq!(model.images, None);
        }
    }
}

#[test]
fn output_image_is_refused_until_built() {
    let mut vars = model_vars();
    vars.insert("MODEL_OUTPUT_MODALITIES", "text");
    assert!(model_problems(&vars).1.is_empty());
    for bad in ["text,image", "image,text", "image"] {
        vars.insert("MODEL_OUTPUT_MODALITIES", bad);
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_OUTPUT_MODALITIES"),
            "{bad}: {problems:?}"
        );
    }
}

#[test]
fn an_image_reaches_the_wire_only_for_alias_model() {
    use adam_model::ModelClient as _;
    let mut vars = model_vars();
    let client = model_problems(&vars).0.client().expect("client");
    assert!(client.input_modalities("large").images.is_none());
    vars.insert("MODEL_INPUT_MODALITIES", "text,image");
    let client = model_problems(&vars).0.client().expect("client");
    assert!(client.input_modalities("large").images.is_some());
    // A subagent on another alias is text only, whatever the deployment said of `MODEL`.
    assert!(client.input_modalities("small").images.is_none());
}
