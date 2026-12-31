//! 命令行子命令控制器（host / probe）（对应 Java 工程中的 `com.aurora.client.controller` 包）。

use std::{net::SocketAddr, time::Duration}; // 引入模块 std::

use aurora_proto::proto::Role; // 引入模块 aurora_proto::proto::Role
use clap::Parser; // 引入模块 clap::Parser

/// 分发 `aurora-client host ...` 子命令。
pub fn run_host(args: Vec<String>) { // 定义公开函数 run_host
    tracing_subscriber::fmt() // 字段/参数 tracing_subscriber
        .with_env_filter( // 调用方法 with_env_filter
            tracing_subscriber::EnvFilter::try_from_default_env() // 字段/参数 tracing_subscriber
                .unwrap_or_else(|_| "aurora_client_lib=info,warn".into()), // 调用方法 unwrap_or_else
        ) // 结束代码块
        .init(); // 调用方法 init

    let host_args = match aurora_host::host::run::Args::try_parse_from( // 绑定变量 host_args
        std::iter::once("aurora-client host".to_string()).chain(args), // 字段/参数 std
    ) { // 执行语句
        Ok(args) => args, // 返回成功结果
        Err(err) => { // 返回错误结果
            err.exit(); // 执行语句
        } // 结束代码块
    }; // 结束代码块

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime"); // 绑定变量 rt
    if let Err(err) = rt.block_on(aurora_host::host::run::run(host_args)) { // 模式匹配条件分支
        eprintln!("aurora-client host failed: {err}"); // 输出控制台信息
        std::process::exit(1); // 字段/参数 std
    } // 结束代码块
} // 结束代码块

/// 分发 `aurora-client probe ...` 子命令。
pub fn run_probe(args: Vec<String>) { // 定义公开函数 run_probe
    tracing_subscriber::fmt() // 字段/参数 tracing_subscriber
        .with_env_filter( // 调用方法 with_env_filter
            tracing_subscriber::EnvFilter::try_from_default_env() // 字段/参数 tracing_subscriber
                .unwrap_or_else(|_| "aurora_p2p=warn".into()), // 调用方法 unwrap_or_else
        ) // 结束代码块
        .init(); // 调用方法 init

    let mut server = None; // 声明可变变量 server
    let mut code = None; // 声明可变变量 code
    let mut role = None; // 声明可变变量 role
    let mut timeout = Duration::from_secs(15); // 声明可变变量 timeout
    let mut args = args.into_iter(); // 声明可变变量 args
    while let Some(arg) = args.next() { // 模式匹配循环
        let mut value = |name: &str| { // 声明可变变量 value
            args.next().unwrap_or_else(|| { // 执行语句
                eprintln!("{name} 缺少参数值"); // 输出控制台信息
                std::process::exit(1); // 字段/参数 std
            }) // 结束代码块
        }; // 结束代码块
        match arg.as_str() { // 模式匹配分支
            "--server" => server = Some(value("--server")), // 匹配分支处理
            "--code" => code = Some(value("--code")), // 匹配分支处理
            "--role" => { // 匹配分支处理
                role = Some(match value("--role").as_str() { // 赋值 role
                    "host" => Role::Host, // 匹配分支处理
                    "controller" => Role::Controller, // 匹配分支处理
                    other => { // 匹配分支处理
                        eprintln!("未知角色: {other}"); // 输出控制台信息
                        std::process::exit(1); // 字段/参数 std
                    } // 结束代码块
                }) // 结束代码块
            } // 结束代码块
            "--timeout" => { // 匹配分支处理
                timeout = Duration::from_secs( // 赋值 timeout
                    value("--timeout") // 调用 value
                        .parse::<u64>() // 调用方法 parse
                        .unwrap_or_else(|_| { // 调用方法 unwrap_or_else
                            eprintln!("--timeout 必须是秒数"); // 输出控制台信息
                            std::process::exit(1); // 字段/参数 std
                        }) // 结束代码块
                        .max(1), // 调用方法 max
                ) // 结束代码块
            } // 结束代码块
            "-h" | "--help" => { // 匹配分支处理
                println!( // 输出控制台信息
                    "aurora-client probe --server IP:PORT --code CODE --role host|controller \
                     [--timeout SECS]" // 执行语句
                ); // 执行语句
                return; // 返回结果
            } // 结束代码块
            other => { // 匹配分支处理
                eprintln!("未知参数: {other}"); // 输出控制台信息
                std::process::exit(1); // 字段/参数 std
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
    let server: SocketAddr = server // 绑定变量 server
        .unwrap_or_else(|| { // 调用方法 unwrap_or_else
            eprintln!("缺少 --server"); // 输出控制台信息
            std::process::exit(1); // 字段/参数 std
        }) // 结束代码块
        .parse() // 调用方法 parse
        .unwrap_or_else(|_| { // 调用方法 unwrap_or_else
            eprintln!("--server 必须为 IP:PORT"); // 输出控制台信息
            std::process::exit(1); // 字段/参数 std
        }); // 结束代码块
    let code = code.unwrap_or_else(|| { // 绑定变量 code
        eprintln!("缺少 --code"); // 输出控制台信息
        std::process::exit(1); // 字段/参数 std
    }); // 结束代码块
    let role = role.unwrap_or_else(|| { // 绑定变量 role
        eprintln!("缺少 --role"); // 输出控制台信息
        std::process::exit(1); // 字段/参数 std
    }); // 结束代码块

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime"); // 绑定变量 rt
    if let Err(err) = rt.block_on(aurora_p2p::p2p::run_probe(server, code, role, timeout)) { // 模式匹配条件分支
        eprintln!("aurora-client probe failed: {err}"); // 输出控制台信息
        std::process::exit(1); // 字段/参数 std
    } // 结束代码块
} // 结束代码块
