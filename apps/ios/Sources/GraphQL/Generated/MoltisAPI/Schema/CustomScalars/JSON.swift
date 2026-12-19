// @generated
// This file was automatically generated and can be edited to
// implement advanced custom scalar functionality.
//
// Any changes to this file will not be overwritten by future
// code generation execution.

@_spi(Internal) @_spi(Execution) import ApolloAPI
import Foundation

extension MoltisAPI {
    /// Object-capable GraphQL `JSON` custom scalar so mutations send real JSON
    /// objects/arrays/primitives instead of JSON-encoded strings.
    enum JSON: CustomScalarType, Hashable, Sendable {
        case null
        case bool(Bool)
        case int(Int)
        case double(Double)
        case string(String)
        case array([JSON])
        case object([String: JSON])

        init(_jsonValue value: JSONValue) throws {
            switch value {
            case is NSNull:
                self = .null
            case let bool as Bool:
                self = .bool(bool)
            case let int as Int:
                self = .int(int)
            case let double as Double:
                self = .double(double)
            case let number as NSNumber:
                if CFGetTypeID(number) == CFBooleanGetTypeID() {
                    self = .bool(number.boolValue)
                } else if Double(number.intValue) == number.doubleValue {
                    self = .int(number.intValue)
                } else {
                    self = .double(number.doubleValue)
                }
            case let string as String:
                self = .string(string)
            case let array as [JSONValue]:
                self = .array(try array.map { try JSON(_jsonValue: $0) })
            case let dict as [String: JSONValue]:
                self = .object(try dict.mapValues { try JSON(_jsonValue: $0) })
            default:
                throw JSONDecodingError.couldNotConvert(value: value, to: JSON.self)
            }
        }

        var _jsonValue: JSONValue {
            switch self {
            case .null:
                return NSNull()
            case let .bool(value):
                return value
            case let .int(value):
                return value
            case let .double(value):
                return value
            case let .string(value):
                return value
            case let .array(values):
                return values.map(\._jsonValue) as JSONValue
            case let .object(dict):
                return dict.mapValues(\._jsonValue) as JSONValue
            }
        }
    }
}
