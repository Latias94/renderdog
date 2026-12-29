use super::*;
use clap::CommandFactory;
#[test]
fn command_matrix() {
    Cli::command().debug_assert();
    for args in [
        "doctor",
        "capture app -d dir --template frame --timeout 10 --open -- --arg file",
        "open foo.rdc",
        "sessions",
        "close --all",
        "thumb foo.rdc -o out.png",
        "ui foo.rdc",
        "info",
        "passes",
        "actions --only-draws --marker test --name foo --annotation key=value --limit 10",
        "state --eid 3 --viewport-index 1 --stage ps",
        "bindings --stage ps --eid 1 --include-unused",
        "shaders --stage vs --disassemble --target spirv",
        "pixel-history 1 2 --rt 3 --eid 9",
        "pick 3 4 --tex 123 --sample 0 --slice 2 --mip 1",
        "buffer 42 --offset 2 --length 4 --eid 3 --format f32 --max-bytes 1024",
        "textures --name foo",
        "resources --kind Buffer --name foo --annotation key=value",
        "annotations --key test",
        "save-rt -o rt.png --rt 2 --eid 3 --format png --mip 0 --sample 1 --slice 0",
        "save-tex 8 -o texture.png --mip 2 --slice 1 --sample 0 --format png",
        "counters --counters a,b",
        "eval 5+6 --eid 2",
        "eval -f code.py",
        "eval -",
        "assert pixel 3 2 --rt 2 --eid 12 --expect 0.1,0.2,0.3,1 --tolerance 0.01",
        "assert count --eq 2 --only-draws --marker hi --name hello --annotation tag=val",
        "assert count --min 2",
        "assert count --max 1",
        "diff a.rdc b.rdc --rt 1 --eid-a 1 --eid-b 2 --tolerance 0.1 --save-diff out.png --serial --pixel-only",
    ] {
        let cli = Cli::try_parse_from(
            [
                "renderdog",
                "--quiet",
                "--allow-eval",
                "--reload",
                "--strict",
                "--state-dir",
                "tmp",
                "--idle-timeout",
                "8",
                "--rpc-timeout",
                "20",
                "--startup-timeout",
                "10",
                "-c",
                "sample.rdc",
                "--session",
                "s-1",
                "--json",
            ]
            .into_iter()
            .chain(args.split_whitespace()),
        )
        .unwrap_or_else(|e| panic!("{args}: {e}"));
        let o = cli.options;
        assert!(o.quiet && o.allow_eval && o.reload && o.strict && o.json);
        assert_eq!(
            (o.idle_timeout, o.rpc_timeout, o.startup_timeout),
            (8, 20, 10)
        );
        assert_eq!(o.session.as_deref(), Some("s-1"));
        if let Command::Capture(c) = cli.command {
            assert_eq!(c.args, ["--arg", "file"]);
        }
    }
}
#[test]
fn conflicting_and_invalid_args() {
    for args in [
        "eval",
        "eval code -f path",
        "info --session ../escape",
        "info --session ..",
        "pick 1 2 --tex 2 --rt 3",
        "assert count",
        "assert count --min 1 --eq 1",
        "assert pixel 1 2 --expect 1,2,x,3,4",
        "assert pixel 1 2 --expect 1,2,3,NaN",
        "diff a b --tolerance NaN",
    ] {
        assert!(
            Cli::try_parse_from(["renderdog"].into_iter().chain(args.split_whitespace())).is_err(),
            "{args}"
        );
    }
}
#[test]
fn global_after_subcommand_and_request_shape() {
    let cli = Cli::parse_from([
        "renderdog",
        "pixel-history",
        "2",
        "3",
        "--json",
        "--rt",
        "4",
        "--session",
        "s",
    ]);
    assert!(cli.options.json);
    let Command::Replay(cmd) = cli.command else {
        panic!()
    };
    assert_eq!(
        cmd.request().unwrap(),
        (methods::PIXEL_HISTORY, json!({"x":2,"y":3,"rt_index":4}))
    );
}
