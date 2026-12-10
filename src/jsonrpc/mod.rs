mod requests;
mod responses;

use crate::sai::Sai;
use serde_json::Value;
use std::io::{self, BufRead, Write};

use self::requests::handle_message;
use responses::parse_error;

pub fn serve<R: BufRead, W: Write>(input: R, mut output: W, sai: &Sai) -> io::Result<()> {
    for line in input.lines() {
        let line = line?;
        let message = match serde_json::from_str::<Value>(&line) {
            Ok(message) => message,
            Err(_) => {
                write_response(&mut output, parse_error())?;
                continue;
            }
        };
        if let Some(response) = handle_message(message, sai) {
            write_response(&mut output, response)?;
        }
    }
    output.flush()
}

fn write_response(output: &mut impl Write, response: Value) -> io::Result<()> {
    serde_json::to_writer(&mut *output, &response)
        .map_err(|error| io::Error::other(error.to_string()))?;
    output.write_all(b"\n")?;
    output.flush()
}

#[cfg(test)]
mod tests;
