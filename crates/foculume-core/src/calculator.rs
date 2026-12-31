pub fn calculate(input: &str) -> Option<String> {
    if input.len() > 512 {
        return None;
    }
    let mut parser = Parser {
        rest: input,
        meaningful: false,
    };
    let n = parser.expr(0, 0)?;
    if !parser.rest.trim().is_empty() || !parser.meaningful {
        return None;
    }
    // 消除常见浮点尾差，同时保留极小结果的有效数字。
    Some(if n == 0.0 {
        "0".into()
    } else if n.abs() < 1e-6 || n.abs() >= 1e15 {
        n.to_string()
    } else {
        format!("{n:.12}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into()
    })
}
struct Parser<'a> {
    rest: &'a str,
    meaningful: bool,
}
impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        self.rest = self.rest.trim_start();
        self.rest.bytes().next()
    }
    fn expr(&mut self, min: u8, depth: u8) -> Option<f64> {
        if depth >= 64 {
            return None;
        }
        let first = self.peek()?;
        let mut n = match first {
            b'+' | b'-' => {
                self.rest = &self.rest[1..];
                self.expr(3, depth + 1)? * if first == b'-' { -1. } else { 1. }
            }
            b'0'..=b'9' | b'.' => {
                let len = self
                    .rest
                    .bytes()
                    .take_while(|b| b.is_ascii_digit() || *b == b'.')
                    .count();
                let (num, rest) = self.rest.split_at(len);
                self.rest = rest;
                num.parse::<f64>().ok()?
            }
            _ => {
                let len = self
                    .rest
                    .bytes()
                    .take_while(u8::is_ascii_alphabetic)
                    .count();
                let (name, rest) = self.rest.split_at(len);
                self.rest = rest;
                self.meaningful |= !name.is_empty();
                match name {
                    "pi" => std::f64::consts::PI,
                    "e" => std::f64::consts::E,
                    _ => {
                        if self.peek()? != b'(' {
                            return None;
                        }
                        self.rest = &self.rest[1..];
                        let x = self.expr(0, depth + 1)?;
                        if self.peek()? != b')' {
                            return None;
                        }
                        self.rest = &self.rest[1..];
                        match name {
                            "" => x,
                            "sqrt" => x.sqrt(),
                            "abs" => x.abs(),
                            "round" => x.round(),
                            "sin" => x.sin(),
                            "cos" => x.cos(),
                            "log" => x.log10(),
                            _ => return None,
                        }
                    }
                }
            }
        };
        while let Some(op) = self.peek() {
            let prec = match op {
                b'+' | b'-' => 1,
                b'*' | b'/' | b'%' => 2,
                b'^' => 3,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.rest = &self.rest[1..];
            self.meaningful = true;
            // 幂右结合，其他运算在同一优先级从左向右求值。
            let r = self.expr(prec + u8::from(op != b'^'), depth + 1)?;
            if !n.is_finite() {
                return None;
            }
            n = match op {
                b'+' => n + r,
                b'-' => n - r,
                b'*' => n * r,
                b'/' => n / r,
                b'%' => n % r,
                _ => n.powf(r),
            };
        }
        n.is_finite().then_some(n)
    }
}
