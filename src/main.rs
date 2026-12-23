use std::process::ExitCode;

fn usage() -> ! {
    eprintln!("usage: pyrs [-d|--dis] [-c CODE | FILE]");
    std::process::exit(2);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut dis = false;
    let mut code: Option<String> = None;
    let mut file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-d" | "--dis" => dis = true,
            "-c" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                code = Some(args[i].clone());
            }
            a if a.starts_with('-') && a.len() > 1 => usage(),
            a => {
                if file.is_some() {
                    usage();
                }
                file = Some(a.to_string());
            }
        }
        i += 1;
    }

    let src = match (code, file) {
        (Some(c), _) => c,
        (None, Some(f)) => match std::fs::read_to_string(&f) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("pyrs: cannot read {f}: {e}");
                return ExitCode::from(2);
            }
        },
        (None, None) => {
            use std::io::Read;
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).unwrap_or_default();
            s
        }
    };

    let compiled = match pyrs::compile(&src) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("SyntaxError: {e}");
            return ExitCode::FAILURE;
        }
    };
    if dis {
        print!("{}", compiled.dis());
        return ExitCode::SUCCESS;
    }

    let mut vm = pyrs::vm::Vm::new();
    match vm.run_module(compiled) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", e.display());
            ExitCode::FAILURE
        }
    }
}
