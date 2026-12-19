// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct SetTalkModeMutation: GraphQLMutation {
    static let operationName: String = "SetTalkMode"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"mutation SetTalkMode($mode: String!) { system { __typename talkMode(mode: $mode) { __typename ok } } }"#
      ))

    public var mode: String

    public init(mode: String) {
      self.mode = mode
    }

    @_spi(Unsafe) public var __variables: Variables? { ["mode": mode] }

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MutationRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("system", System.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        SetTalkModeMutation.Data.self
      ] }

      var system: System { __data["system"] }

      /// System
      ///
      /// Parent Type: `SystemMutation`
      nonisolated struct System: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.SystemMutation }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("talkMode", TalkMode.self, arguments: ["mode": .variable("mode")]),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          SetTalkModeMutation.Data.System.self
        ] }

        /// Set talk mode.
        var talkMode: TalkMode { __data["talkMode"] }

        /// System.TalkMode
        ///
        /// Parent Type: `BoolResult`
        nonisolated struct TalkMode: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.BoolResult }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("ok", Bool.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            SetTalkModeMutation.Data.System.TalkMode.self
          ] }

          var ok: Bool { __data["ok"] }
        }
      }
    }
  }

}